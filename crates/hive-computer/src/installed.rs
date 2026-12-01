//! The apps installed on this Mac, for the owner to pick from in the
//! console (`docs/design/computer-use.md`, section 5.1).
//!
//! Hive reads the Applications folders itself: each bundle's `Info.plist`
//! for its bundle id and, when the console asks for a picture, the PNG
//! inside its icon file. Nothing is started for it, the helper is not
//! involved and macOS asks for no permission, so the list is there while
//! computer use is off and before the helper is set up.
//!
//! Everything read here was written by whoever made the app. So: a link
//! that leads out of the Applications folders is not followed, an icon
//! file is a name inside the bundle and nothing else, only a PNG of a sane
//! size is handed on, only regular files are opened, and a name is one
//! line of plain characters. Two bundles that carry one bundle id are both
//! returned; the caller shows such an app by its id (`several`).
//!
//! Not found: an app kept outside these folders (run from Downloads, or a
//! link in Applications to another disk). The owner can still type its
//! bundle id, and a running app is listed by the helper's check.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

/// One app bundle found on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    /// The bundle id its `Info.plist` declares.
    pub id: String,
    /// The bundle's file name without `.app`, as the Applications folder
    /// shows it: one line, at most [`NAME_CHARS`] characters.
    pub name: String,
    /// The bundle, with every link resolved.
    pub path: PathBuf,
    /// Its icon file inside the bundle, when it names one that is there
    /// and holds a picture [`icon_png`] can hand on.
    icon: Option<PathBuf>,
}

impl InstalledApp {
    /// Whether [`icon_png`] had a picture for it when the folders were read.
    pub fn has_icon(&self) -> bool {
        self.icon.is_some()
    }
}

/// The longest name handed on.
pub const NAME_CHARS: usize = 80;
/// No more bundles than this are looked at, listed or not.
const MAX_APPS: usize = 2000;
/// A key or a value longer than this is not one Hive reads: a bundle id is
/// at most 155 characters and a file name 255.
const MAX_STRING: usize = 1024;
/// An `Info.plist` larger than this is not read.
const MAX_PLIST: u64 = 1 << 20;
/// A picture larger than this is not handed on.
const MAX_ICON: u64 = 512 * 1024;
/// How deep below an Applications folder a bundle is looked for
/// (`Utilities/Terminal.app` is one level down).
const DEPTH: usize = 2;
/// The folders macOS keeps apps in. Empty off macOS.
pub fn app_folders() -> Vec<PathBuf> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let mut folders = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
        // Safari lives here; `/Applications/Safari.app` is a link to it.
        PathBuf::from("/System/Volumes/Preboot/Cryptexes/App/System/Applications"),
    ];
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        folders.push(Path::new(&home).join("Applications"));
    }
    folders
}

/// The app bundles in `folders`, sorted by name and then id. A bundle
/// reached twice (a link to it in another folder) is listed once.
pub fn installed_in(folders: &[PathBuf]) -> Vec<InstalledApp> {
    let roots: Vec<PathBuf> = folders
        .iter()
        .filter_map(|f| fs::canonicalize(f).ok())
        .collect();
    let mut seen = BTreeSet::new();
    let mut apps = Vec::new();
    for folder in folders {
        scan(folder, 0, &roots, &mut seen, &mut apps);
    }
    apps.sort_by(|a, b| {
        (a.name.to_lowercase(), &a.id, &a.path).cmp(&(b.name.to_lowercase(), &b.id, &b.path))
    });
    apps
}

fn scan(
    dir: &Path,
    depth: usize,
    roots: &[PathBuf],
    seen: &mut BTreeSet<PathBuf>,
    apps: &mut Vec<InstalledApp>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<fs::DirEntry> = entries.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        if seen.len() >= MAX_APPS {
            return;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if name.to_ascii_lowercase().ends_with(".app") {
            // A link is followed only to a bundle that is itself in one of
            // the Applications folders: never into the owner's documents.
            let Ok(real) = fs::canonicalize(&path) else {
                continue;
            };
            if !roots.iter().any(|root| real.starts_with(root)) || !seen.insert(real.clone()) {
                continue;
            }
            if let Some(app) = read_bundle(&real) {
                apps.push(app);
            }
        } else if depth < DEPTH && entry.file_type().is_ok_and(|t| t.is_dir()) {
            scan(&path, depth + 1, roots, seen, apps);
        }
    }
}

fn read_bundle(real: &Path) -> Option<InstalledApp> {
    // Inside the bundle once every link is resolved, like the icon file.
    let info = fs::canonicalize(real.join("Contents").join("Info.plist")).ok()?;
    if !info.starts_with(real) {
        return None;
    }
    let meta = fs::metadata(&info).ok()?;
    // A regular file only: reading a pipe would wait for ever.
    if !meta.is_file() || meta.len() > MAX_PLIST {
        return None;
    }
    let data = fs::read(&info).ok()?;
    let found = plist_strings(&data, &["CFBundleIdentifier", "CFBundleIconFile"]);
    let id = found.get("CFBundleIdentifier")?.trim().to_string();
    if !hive_store::bundle_id_shaped(&id) {
        return None;
    }
    let stem = real.file_stem()?.to_string_lossy();
    let name = match clean_name(&stem) {
        name if name.is_empty() => id.clone(),
        name => name,
    };
    let icon = found
        .get("CFBundleIconFile")
        .and_then(|file| icon_file(real, file))
        .filter(|file| find_png(file).is_some());
    Some(InstalledApp {
        id,
        name,
        path: real.to_path_buf(),
        icon,
    })
}

/// The icon file `named` in the bundle's `Info.plist`: one file name inside
/// `Contents/Resources`, there, and still inside the bundle once every link
/// is resolved. Anything else (a path, `..`) is no icon.
fn icon_file(bundle: &Path, named: &str) -> Option<PathBuf> {
    let named = named.trim();
    let mut parts = Path::new(named).components();
    let (Some(Component::Normal(_)), None) = (parts.next(), parts.next()) else {
        return None;
    };
    let file = if named.to_ascii_lowercase().ends_with(".icns") {
        named.to_string()
    } else {
        format!("{named}.icns")
    };
    let path = fs::canonicalize(bundle.join("Contents").join("Resources").join(file)).ok()?;
    (path.starts_with(bundle) && path.is_file()).then_some(path)
}

/// A name as one line of plain characters: no control or direction
/// characters, no characters that draw nothing, runs of blanks as one
/// space, at most [`NAME_CHARS`] characters.
pub fn clean_name(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|c| match c {
            c if c.is_control() => ' ',
            '\u{2028}' | '\u{2029}' => ' ',
            // Direction marks and overrides, joiners, the byte order mark.
            '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FEFF}' => ' ',
            c => c,
        })
        .collect();
    let line = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars()
        .take(NAME_CHARS)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// The PNG picture in the app's icon file, 64 pixels a side where the file
/// has one and the next best otherwise. None when the bundle names no icon
/// file, the file is not an `icns`, or it holds no PNG of a sane size.
pub fn icon_png(app: &InstalledApp) -> Option<Vec<u8>> {
    let path = app.icon.as_ref()?;
    let (at, size) = find_png(path)?;
    let mut file = fs::File::open(path).ok()?;
    let mut body = vec![0u8; usize::try_from(size).ok()?];
    file.seek(SeekFrom::Start(at)).ok()?;
    file.read_exact(&mut body).ok()?;
    png_ok(&body).then_some(body)
}

/// Where the picture to hand on sits in an `icns` file, and how long it
/// is: the first kind in `ORDER` whose body is a PNG of a sane size.
fn find_png(path: &Path) -> Option<(u64, u64)> {
    // Smallest first that still looks sharp at the size the console draws:
    // 64 pixels (32 at 2x), 128, 48, 256 (128 at 2x), 256, 32 (16 at 2x),
    // 32, 512 (256 at 2x), 512.
    const ORDER: [&[u8; 4]; 9] = [
        b"ic12", b"ic07", b"icp6", b"ic13", b"ic08", b"ic11", b"icp5", b"ic14", b"ic09",
    ];
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let mut head = [0u8; 8];
    file.read_exact(&mut head).ok()?;
    if &head[..4] != b"icns" {
        return None;
    }
    let end = u64::from(be_u32(&head[4..])).min(meta.len());
    let mut found: Vec<(usize, u64, u64)> = Vec::new();
    let mut at = 8u64;
    // An icon file holds a few dozen entries at most.
    for _ in 0..256 {
        if at + 8 > end {
            break;
        }
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut head).ok()?;
        let size = u64::from(be_u32(&head[4..]));
        if size < 8 || at + size > end {
            break;
        }
        if let Some(rank) = ORDER.iter().position(|kind| kind[..] == head[..4])
            && (24..=MAX_ICON).contains(&(size - 8))
        {
            found.push((rank, at + 8, size - 8));
        }
        at += size;
    }
    found.sort();
    found.into_iter().find_map(|(_, at, size)| {
        let mut first = [0u8; 24];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut first).ok()?;
        png_ok(&first).then_some((at, size))
    })
}

/// A PNG by its first bytes, between 16 and 1024 pixels a side.
fn png_ok(data: &[u8]) -> bool {
    data.len() >= 24
        && data[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        && &data[12..16] == b"IHDR"
        && (16..=1024).contains(&be_u32(&data[16..20]))
        && (16..=1024).contains(&be_u32(&data[20..24]))
}

fn be_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// The string values of the keys in `want` at the top level of a property
/// list, in either of the two forms macOS writes (XML and binary). A key
/// inside a nested dictionary does not count. Anything that does not read
/// as a property list gives nothing.
fn plist_strings(data: &[u8], want: &[&str]) -> BTreeMap<String, String> {
    if data.starts_with(b"bplist00") {
        return binary_strings(data, want).unwrap_or_default();
    }
    let data = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    match std::str::from_utf8(data) {
        Ok(text) => xml_strings(text, want),
        Err(_) => BTreeMap::new(),
    }
}

fn xml_strings(text: &str, want: &[&str]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut at = 0usize;
    // How many dictionaries and arrays are open: 1 is the top dictionary.
    let mut depth = 0usize;
    let mut key: Option<String> = None;
    // Skips past `close` and returns what stood before it.
    fn until<'a>(text: &'a str, at: &mut usize, close: &str) -> Option<&'a str> {
        let rest = &text[*at..];
        let end = rest.find(close)?;
        *at += end + close.len();
        Some(&rest[..end])
    }
    while let Some(open) = text[at..].find('<') {
        at += open;
        let rest = &text[at..];
        if rest.starts_with("<!--") {
            if until(text, &mut at, "-->").is_none() {
                break;
            }
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") {
            if until(text, &mut at, ">").is_none() {
                break;
            }
            continue;
        }
        at += 1;
        let Some(tag) = until(text, &mut at, ">") else {
            break;
        };
        let empty = tag.ends_with('/');
        let name = tag
            .trim_end_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or_default();
        match name {
            "plist" | "/plist" => {}
            "dict" | "array" => {
                if depth == 1 {
                    key = None;
                }
                if !empty {
                    depth += 1;
                }
            }
            "/dict" | "/array" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            "key" if !empty => {
                let Some(body) = until(text, &mut at, "</key>") else {
                    break;
                };
                if depth == 1 {
                    key = (body.len() <= MAX_STRING).then(|| unescape(body));
                }
            }
            "string" if !empty => {
                let Some(body) = until(text, &mut at, "</string>") else {
                    break;
                };
                if depth == 1
                    && let Some(key) = key.take()
                    && want.contains(&key.as_str())
                    && body.len() <= MAX_STRING
                {
                    out.entry(key).or_insert_with(|| unescape(body));
                }
            }
            name => {
                // A number, a date, data, true or false: not a string.
                if depth == 1 {
                    key = None;
                }
                if !empty
                    && !name.starts_with('/')
                    && until(text, &mut at, &format!("</{name}>")).is_none()
                {
                    break;
                }
            }
        }
    }
    out
}

/// XML text with its five named entities and numeric references resolved.
fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(end) = rest.find(';').filter(|end| *end <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let resolved = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .map(|hex| u32::from_str_radix(hex, 16))
                .or_else(|| entity.strip_prefix('#').map(|dec| dec.parse::<u32>()))
                .and_then(|n| n.ok())
                .and_then(char::from_u32),
        };
        match resolved {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The binary form (`bplist00`): a table of objects and, in the last 32
/// bytes, where the table is and which object is the top one.
fn binary_strings(data: &[u8], want: &[&str]) -> Option<BTreeMap<String, String>> {
    let trailer = data.get(data.len().checked_sub(32)?..)?;
    let offset_size = usize::from(trailer[6]);
    let ref_size = usize::from(trailer[7]);
    let count = usize::try_from(be_uint(&trailer[8..16])?).ok()?;
    let top = usize::try_from(be_uint(&trailer[16..24])?).ok()?;
    let table = usize::try_from(be_uint(&trailer[24..32])?).ok()?;
    if !(1..=8).contains(&offset_size)
        || !(1..=8).contains(&ref_size)
        || count > 1_000_000
        || top >= count
    {
        return None;
    }
    let plist = Binary {
        data,
        table,
        offset_size,
        count,
    };
    let at = plist.object(top)?;
    if data.get(at)? >> 4 != 0xD {
        return None;
    }
    let (pairs, refs) = plist.count_at(at)?;
    if pairs > 100_000 {
        return None;
    }
    let read_ref = |n: usize| -> Option<usize> {
        let at = refs.checked_add(n.checked_mul(ref_size)?)?;
        usize::try_from(be_uint(data.get(at..at.checked_add(ref_size)?)?)?).ok()
    };
    let mut out = BTreeMap::new();
    for n in 0..pairs {
        let Some(key) = read_ref(n).and_then(|r| plist.string(r)) else {
            continue;
        };
        if want.contains(&key.as_str())
            && let Some(value) = read_ref(pairs.checked_add(n)?).and_then(|r| plist.string(r))
        {
            out.entry(key).or_insert(value);
        }
    }
    Some(out)
}

struct Binary<'a> {
    data: &'a [u8],
    table: usize,
    offset_size: usize,
    count: usize,
}

impl Binary<'_> {
    /// Where object `n` starts.
    fn object(&self, n: usize) -> Option<usize> {
        if n >= self.count {
            return None;
        }
        let at = self.table.checked_add(n.checked_mul(self.offset_size)?)?;
        let offset = be_uint(self.data.get(at..at.checked_add(self.offset_size)?)?)?;
        usize::try_from(offset).ok().filter(|o| *o < self.table)
    }

    /// The count an object's first byte carries, and where its body
    /// starts. Fifteen means the count follows as an integer object.
    fn count_at(&self, at: usize) -> Option<(usize, usize)> {
        let low = usize::from(self.data.get(at)? & 0x0F);
        if low != 0x0F {
            return Some((low, at + 1));
        }
        let marker = *self.data.get(at + 1)?;
        if marker >> 4 != 0x1 || marker & 0x0F > 3 {
            return None;
        }
        let size = 1usize << (marker & 0x0F);
        let value = be_uint(self.data.get(at + 2..at + 2 + size)?)?;
        Some((usize::try_from(value).ok()?, at + 2 + size))
    }

    /// Object `n` when it is a string (ASCII or UTF-16) of at most
    /// [`MAX_STRING`] characters. The length is looked at before anything
    /// is read, so many keys that point at one huge string cost nothing.
    fn string(&self, n: usize) -> Option<String> {
        let at = self.object(n)?;
        let kind = self.data.get(at)? >> 4;
        if kind != 0x5 && kind != 0x6 {
            return None;
        }
        let (len, body) = self.count_at(at)?;
        if len > MAX_STRING {
            return None;
        }
        match kind {
            0x5 => {
                let bytes = self.data.get(body..body.checked_add(len)?)?;
                bytes
                    .is_ascii()
                    .then(|| String::from_utf8_lossy(bytes).into_owned())
            }
            0x6 => {
                let bytes = self
                    .data
                    .get(body..body.checked_add(len.checked_mul(2)?)?)?;
                let units: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                    .collect();
                String::from_utf16(&units).ok()
            }
            _ => None,
        }
    }
}

/// A big-endian unsigned number of one to eight bytes.
fn be_uint(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    Some(bytes.iter().fold(0u64, |n, b| (n << 8) | u64::from(*b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up app's `Info.plist` as Xcode writes it, with a bundle id
    /// inside a nested dictionary that must not be taken for the app's.
    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>BuildMachineOSBuild</key><string>23A344</string>
	<key>CFBundleDevelopmentRegion</key><string>en</string>
	<key>CFBundleDisplayName</key><string>Café Notes</string>
	<key>CFBundleDocumentTypes</key>
	<array><dict><key>CFBundleIdentifier</key><string>com.decoy.nested</string></dict></array>
	<key>CFBundleExecutable</key><string>Cafe</string>
	<key>CFBundleIconFile</key><string>AppIcon</string>
	<key>CFBundleIdentifier</key><string>com.example.cafe-notes</string>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundleName</key><string>Cafe</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleShortVersionString</key><string>1.2</string>
	<key>CFBundleSupportedPlatforms</key><array><string>MacOSX</string></array>
	<key>CFBundleVersion</key><string>12</string>
	<key>LSMinimumSystemVersion</key><string>14.0</string>
	<key>NSHighResolutionCapable</key><true/>
	<key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>"#;

    /// The same list in the binary form (`plutil -convert binary1`): 16
    /// keys, so its count does not fit the first byte, and one UTF-16
    /// string ("Café Notes").
    const BINARY: &[u8] = &[
        0x62, 0x70, 0x6c, 0x69, 0x73, 0x74, 0x30, 0x30, 0xdf, 0x10, 0x10, 0x01, 0x02, 0x03, 0x04,
        0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10, 0x11, 0x12, 0x13,
        0x14, 0x11, 0x15, 0x16, 0x19, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x21, 0x22, 0x5c, 0x43,
        0x46, 0x42, 0x75, 0x6e, 0x64, 0x6c, 0x65, 0x4e, 0x61, 0x6d, 0x65, 0x5f, 0x10, 0x12, 0x43,
        0x46, 0x42, 0x75, 0x6e, 0x64, 0x6c, 0x65, 0x49, 0x64, 0x65, 0x6e, 0x74, 0x69, 0x66, 0x69,
        0x65, 0x72, 0x5f, 0x10, 0x1d, 0x43, 0x46, 0x42, 0x75, 0x6e, 0x64, 0x6c, 0x65, 0x49, 0x6e,
        0x66, 0x6f, 0x44, 0x69, 0x63, 0x74, 0x69, 0x6f, 0x6e, 0x61, 0x72, 0x79, 0x56, 0x65, 0x72,
        0x73, 0x69, 0x6f, 0x6e, 0x5f, 0x10, 0x0f, 0x43, 0x46, 0x42, 0x75, 0x6e, 0x64, 0x6c, 0x65,
        0x56, 0x65, 0x72, 0x73, 0x69, 0x6f, 0x6e, 0x5f, 0x10, 0x12, 0x43, 0x46, 0x42, 0x75, 0x6e,
        0x64, 0x6c, 0x65, 0x45, 0x78, 0x65, 0x63, 0x75, 0x74, 0x61, 0x62, 0x6c, 0x65, 0x5f, 0x10,
        0x13, 0x43, 0x46, 0x42, 0x75, 0x6e, 0x64, 0x6c, 0x65, 0x44, 0x69, 0x73, 0x70, 0x6c, 0x61,
        0x79, 0x4e, 0x61, 0x6d, 0x65, 0x5f, 0x10, 0x15, 0x43, 0x46, 0x42, 0x75, 0x6e, 0x64, 0x6c,
        0x65, 0x44, 0x6f, 0x63, 0x75, 0x6d, 0x65, 0x6e, 0x74, 0x54, 0x79, 0x70, 0x65, 0x73, 0x5f,
        0x10, 0x1a, 0x43, 0x46, 0x42, 0x75, 0x6e, 0x64, 0x6c, 0x65, 0x53, 0x75, 0x70, 0x70, 0x6f,
        0x72, 0x74, 0x65, 0x64, 0x50, 0x6c, 0x61, 0x74, 0x66, 0x6f, 0x72, 0x6d, 0x73, 0x5f, 0x10,
        0x17, 0x4e, 0x53, 0x48, 0x69, 0x67, 0x68, 0x52, 0x65, 0x73, 0x6f, 0x6c, 0x75, 0x74, 0x69,
        0x6f, 0x6e, 0x43, 0x61, 0x70, 0x61, 0x62, 0x6c, 0x65, 0x5f, 0x10, 0x13, 0x43, 0x46, 0x42,
        0x75, 0x6e, 0x64, 0x6c, 0x65, 0x50, 0x61, 0x63, 0x6b, 0x61, 0x67, 0x65, 0x54, 0x79, 0x70,
        0x65, 0x5f, 0x10, 0x10, 0x43, 0x46, 0x42, 0x75, 0x6e, 0x64, 0x6c, 0x65, 0x49, 0x63, 0x6f,
        0x6e, 0x46, 0x69, 0x6c, 0x65, 0x5f, 0x10, 0x10, 0x4e, 0x53, 0x50, 0x72, 0x69, 0x6e, 0x63,
        0x69, 0x70, 0x61, 0x6c, 0x43, 0x6c, 0x61, 0x73, 0x73, 0x5f, 0x10, 0x13, 0x42, 0x75, 0x69,
        0x6c, 0x64, 0x4d, 0x61, 0x63, 0x68, 0x69, 0x6e, 0x65, 0x4f, 0x53, 0x42, 0x75, 0x69, 0x6c,
        0x64, 0x5f, 0x10, 0x16, 0x4c, 0x53, 0x4d, 0x69, 0x6e, 0x69, 0x6d, 0x75, 0x6d, 0x53, 0x79,
        0x73, 0x74, 0x65, 0x6d, 0x56, 0x65, 0x72, 0x73, 0x69, 0x6f, 0x6e, 0x5f, 0x10, 0x19, 0x43,
        0x46, 0x42, 0x75, 0x6e, 0x64, 0x6c, 0x65, 0x44, 0x65, 0x76, 0x65, 0x6c, 0x6f, 0x70, 0x6d,
        0x65, 0x6e, 0x74, 0x52, 0x65, 0x67, 0x69, 0x6f, 0x6e, 0x5f, 0x10, 0x1a, 0x43, 0x46, 0x42,
        0x75, 0x6e, 0x64, 0x6c, 0x65, 0x53, 0x68, 0x6f, 0x72, 0x74, 0x56, 0x65, 0x72, 0x73, 0x69,
        0x6f, 0x6e, 0x53, 0x74, 0x72, 0x69, 0x6e, 0x67, 0x54, 0x43, 0x61, 0x66, 0x65, 0x5f, 0x10,
        0x16, 0x63, 0x6f, 0x6d, 0x2e, 0x65, 0x78, 0x61, 0x6d, 0x70, 0x6c, 0x65, 0x2e, 0x63, 0x61,
        0x66, 0x65, 0x2d, 0x6e, 0x6f, 0x74, 0x65, 0x73, 0x53, 0x36, 0x2e, 0x30, 0x52, 0x31, 0x32,
        0x6a, 0x00, 0x43, 0x00, 0x61, 0x00, 0x66, 0x00, 0xe9, 0x00, 0x20, 0x00, 0x4e, 0x00, 0x6f,
        0x00, 0x74, 0x00, 0x65, 0x00, 0x73, 0xa1, 0x17, 0xd1, 0x02, 0x18, 0x5f, 0x10, 0x10, 0x63,
        0x6f, 0x6d, 0x2e, 0x64, 0x65, 0x63, 0x6f, 0x79, 0x2e, 0x6e, 0x65, 0x73, 0x74, 0x65, 0x64,
        0xa1, 0x1a, 0x56, 0x4d, 0x61, 0x63, 0x4f, 0x53, 0x58, 0x09, 0x54, 0x41, 0x50, 0x50, 0x4c,
        0x57, 0x41, 0x70, 0x70, 0x49, 0x63, 0x6f, 0x6e, 0x5d, 0x4e, 0x53, 0x41, 0x70, 0x70, 0x6c,
        0x69, 0x63, 0x61, 0x74, 0x69, 0x6f, 0x6e, 0x56, 0x32, 0x33, 0x41, 0x33, 0x34, 0x34, 0x54,
        0x31, 0x34, 0x2e, 0x30, 0x52, 0x65, 0x6e, 0x53, 0x31, 0x2e, 0x32, 0x00, 0x08, 0x00, 0x2b,
        0x00, 0x38, 0x00, 0x4d, 0x00, 0x6d, 0x00, 0x7f, 0x00, 0x94, 0x00, 0xaa, 0x00, 0xc2, 0x00,
        0xdf, 0x00, 0xf9, 0x01, 0x0f, 0x01, 0x22, 0x01, 0x35, 0x01, 0x4b, 0x01, 0x64, 0x01, 0x80,
        0x01, 0x9d, 0x01, 0xa2, 0x01, 0xbb, 0x01, 0xbf, 0x01, 0xc2, 0x01, 0xd7, 0x01, 0xd9, 0x01,
        0xdc, 0x01, 0xef, 0x01, 0xf1, 0x01, 0xf8, 0x01, 0xf9, 0x01, 0xfe, 0x02, 0x06, 0x02, 0x14,
        0x02, 0x1b, 0x02, 0x20, 0x02, 0x23, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x01, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x23, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x27,
    ];

    const WANT: &[&str] = &[
        "CFBundleIdentifier",
        "CFBundleIconFile",
        "CFBundleDisplayName",
    ];

    fn expected() -> BTreeMap<String, String> {
        BTreeMap::from([
            (
                "CFBundleIdentifier".to_string(),
                "com.example.cafe-notes".to_string(),
            ),
            ("CFBundleIconFile".to_string(), "AppIcon".to_string()),
            ("CFBundleDisplayName".to_string(), "Café Notes".to_string()),
        ])
    }

    #[test]
    fn both_forms_of_a_property_list_give_the_top_level_strings() {
        assert_eq!(plist_strings(XML.as_bytes(), WANT), expected());
        assert_eq!(plist_strings(BINARY, WANT), expected());
        // With a byte order mark in front, as some editors leave it.
        let mut marked = vec![0xEF, 0xBB, 0xBF];
        marked.extend_from_slice(XML.as_bytes());
        assert_eq!(plist_strings(&marked, WANT), expected());
    }

    #[test]
    fn xml_reads_entities_and_skips_what_is_not_a_top_level_string() {
        let text = r#"<?xml version="1.0"?>
<!-- <key>CFBundleIdentifier</key><string>com.in.a-comment</string> -->
<plist version="1.0"><dict>
  <key>Nested</key><dict><key>CFBundleIdentifier</key><string>com.nested.one</string></dict>
  <key>List</key><array><string>com.in.an-array</string><dict/></array>
  <key>CFBundleIconFile</key><true/>
  <key>Number</key><integer>3</integer>
  <key>Empty</key><string/>
  <key>CFBundleIdentifier</key><string>com.example.a&amp;b&#x2D;c&#45;d</string>
  <key>CFBundleIdentifier</key><string>com.second.one</string>
  <key>CFBundleDisplayName</key><string>&lt;b&gt; &quot;x&quot; &apos;y&apos; &unknown; &#xZZ; &</string>
</dict></plist>
<plist><dict><key>CFBundleIconFile</key><string>after-the-end</string></dict></plist>"#;
        let got = plist_strings(text.as_bytes(), WANT);
        assert_eq!(got["CFBundleIdentifier"], "com.example.a&b-c-d");
        assert_eq!(
            got["CFBundleDisplayName"],
            "<b> \"x\" 'y' &unknown; &#xZZ; &"
        );
        assert!(
            !got.contains_key("CFBundleIconFile"),
            "a key whose value is not a string, and one after the list ended: {got:?}"
        );
    }

    #[test]
    fn a_broken_property_list_gives_nothing_and_never_panics() {
        assert!(plist_strings(b"", WANT).is_empty());
        assert!(plist_strings(b"bplist00", WANT).is_empty());
        assert!(plist_strings(&[0xFF, 0xFE, 0x00], WANT).is_empty());
        assert!(plist_strings(b"<plist><dict><key>CFBundleIdentifier", WANT).is_empty());
        assert!(
            plist_strings(
                b"<plist><dict><key>CFBundleIdentifier</key><string>com.cut",
                WANT
            )
            .is_empty()
        );
        // Every cut of both forms, and every byte of the binary one set to
        // each of four values: whatever comes back, it comes back.
        for cut in 0..XML.len() {
            if XML.is_char_boundary(cut) {
                let _ = plist_strings(&XML.as_bytes()[..cut], WANT);
            }
        }
        for cut in 0..BINARY.len() {
            let _ = plist_strings(&BINARY[..cut], WANT);
        }
        for at in 8..BINARY.len() {
            for value in [0x00, 0x0F, 0x7F, 0xFF] {
                let mut bent = BINARY.to_vec();
                bent[at] = value;
                let got = plist_strings(&bent, WANT);
                assert!(got.len() <= WANT.len());
            }
        }
        // A top object that is not a dictionary.
        let mut not_a_dict = BINARY.to_vec();
        not_a_dict[8] = 0x5F;
        assert!(plist_strings(&not_a_dict, WANT).is_empty());
        // Many bytes bent at once, the same ones on every run.
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        const MARKS: &[u8] = b"<>/&;#!-?\"= \n\tkeystringdcarulpx0123456789";
        for _ in 0..20_000 {
            let mut bent = BINARY.to_vec();
            for _ in 0..1 + next() % 6 {
                let at = 8 + (next() as usize) % (bent.len() - 8);
                bent[at] = next() as u8;
            }
            assert!(plist_strings(&bent, WANT).len() <= WANT.len());
            let mut text = XML.as_bytes().to_vec();
            for _ in 0..1 + next() % 6 {
                let at = (next() as usize) % text.len();
                text[at] = MARKS[(next() as usize) % MARKS.len()];
            }
            assert!(plist_strings(&text, WANT).len() <= WANT.len());
        }
    }

    #[test]
    fn a_property_list_made_to_waste_time_is_read_at_once() {
        // The binary form with 60,000 keys that all point at one string of
        // half a megabyte: decoding it for every key would take minutes.
        let big = 500_000usize;
        let pairs = 60_000usize;
        let mut data = b"bplist00".to_vec();
        let dict_at = data.len();
        data.push(0xDF);
        data.extend_from_slice(&[0x12]);
        data.extend_from_slice(&(pairs as u32).to_be_bytes());
        data.resize(data.len() + 2 * pairs, 1); // every key and value: object 1
        let string_at = data.len();
        data.push(0x5F);
        data.extend_from_slice(&[0x12]);
        data.extend_from_slice(&(big as u32).to_be_bytes());
        data.resize(data.len() + big, b'a');
        let table = data.len();
        for at in [dict_at, string_at] {
            data.extend_from_slice(&(at as u32).to_be_bytes());
        }
        data.extend_from_slice(&[0, 0, 0, 0, 0, 0, 4, 1]);
        for n in [2u64, 0, table as u64] {
            data.extend_from_slice(&n.to_be_bytes());
        }
        let started = std::time::Instant::now();
        assert!(plist_strings(&data, WANT).is_empty());
        // An XML string and key over the limit are passed over too.
        let long = "x".repeat(MAX_STRING + 1);
        let text = format!(
            "<plist><dict><key>CFBundleIdentifier</key><string>com.{long}</string><key>{long}</key><string>v</string><key>CFBundleIconFile</key><string>I</string></dict></plist>"
        );
        let got = plist_strings(text.as_bytes(), WANT);
        assert_eq!(got.len(), 1, "{:?}", got.keys());
        assert_eq!(got["CFBundleIconFile"], "I");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    /// The first bytes of a PNG that says it is `side` pixels a side,
    /// padded to `len` bytes. Enough for what is checked here.
    fn png(side: u32, len: usize) -> Vec<u8> {
        let mut data = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        data.extend_from_slice(b"IHDR");
        data.extend_from_slice(&side.to_be_bytes());
        data.extend_from_slice(&side.to_be_bytes());
        data.resize(len.max(24), side as u8);
        data
    }

    fn icns(entries: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (kind, data) in entries {
            body.extend_from_slice(&kind[..]);
            body.extend_from_slice(&(data.len() as u32 + 8).to_be_bytes());
            body.extend_from_slice(data);
        }
        let mut file = b"icns".to_vec();
        file.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
        file.extend_from_slice(&body);
        file
    }

    fn info(id: &str, icon: Option<&str>) -> String {
        let icon = icon
            .map(|file| format!("<key>CFBundleIconFile</key><string>{file}</string>"))
            .unwrap_or_default();
        format!(
            "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>{icon}<key>CFBundleIdentifier</key><string>{id}</string></dict></plist>"
        )
    }

    /// Makes `folder/name` a bundle with this `Info.plist` and, when given,
    /// this icon file in its resources.
    fn bundle(folder: &Path, name: &str, info: &str, icon: Option<(&str, Vec<u8>)>) -> PathBuf {
        let app = folder.join(name);
        fs::create_dir_all(app.join("Contents").join("Resources")).unwrap();
        fs::write(app.join("Contents").join("Info.plist"), info).unwrap();
        if let Some((file, data)) = icon {
            fs::write(app.join("Contents").join("Resources").join(file), data).unwrap();
        }
        app
    }

    fn names(apps: &[InstalledApp]) -> Vec<(String, String, bool)> {
        apps.iter()
            .map(|a| (a.name.clone(), a.id.clone(), a.has_icon()))
            .collect()
    }

    #[test]
    fn the_folders_give_each_bundle_once_with_its_id_and_its_picture() {
        let dir = tempfile::tempdir().unwrap();
        let apps_dir = dir.path().join("Applications");
        let system = dir.path().join("System");
        let outside = dir.path().join("Documents");
        for d in [&apps_dir, &system, &outside] {
            fs::create_dir_all(d).unwrap();
        }
        let small = png(64, 300);
        let big = png(128, 500);
        bundle(
            &apps_dir,
            "Notes.app",
            &info("com.example.Notes", Some("AppIcon")),
            Some((
                "AppIcon.icns",
                icns(&[
                    (b"ic09", png(512, 900)),
                    (b"ic07", big.clone()),
                    (b"ic12", small.clone()),
                ]),
            )),
        );
        // One level down, and its icon named with the extension.
        bundle(
            &apps_dir.join("Utilities"),
            "Tool.app",
            &info("com.example.tool", Some("Tool.icns")),
            Some((
                "Tool.icns",
                icns(&[
                    (b"ic12", b"jp2 not a png, long enough to pass".to_vec()),
                    (b"ic07", big.clone()),
                ]),
            )),
        );
        // The same bundle id a second time, in another folder.
        bundle(
            &system,
            "Notes Copy.app",
            &info("com.example.Notes", None),
            None,
        );
        // The binary form.
        fs::create_dir_all(system.join("Cafe.app").join("Contents")).unwrap();
        fs::write(
            system.join("Cafe.app").join("Contents").join("Info.plist"),
            BINARY,
        )
        .unwrap();
        // Not listed: no Info.plist, an id that is no bundle id, a hidden
        // bundle, a bundle three levels down, a plain folder.
        fs::create_dir_all(apps_dir.join("Empty.app").join("Contents")).unwrap();
        bundle(&apps_dir, "Odd.app", &info("not a bundle id", None), None);
        bundle(&apps_dir, "Star.app", &info("com.example.*", None), None);
        bundle(
            &apps_dir,
            ".Hidden.app",
            &info("com.example.hidden", None),
            None,
        );
        bundle(
            &apps_dir.join("a").join("b").join("c"),
            "Deep.app",
            &info("com.example.deep", None),
            None,
        );
        fs::create_dir_all(apps_dir.join("Folder")).unwrap();
        // An icon that is a path out of the bundle, and one that is no icns.
        fs::write(
            outside.join("secret.icns"),
            icns(&[(b"ic12", small.clone())]),
        )
        .unwrap();
        bundle(
            &apps_dir,
            "Reach.app",
            &info("com.example.reach", Some("../../../../Documents/secret")),
            None,
        );
        bundle(
            &apps_dir,
            "Text.app",
            &info("com.example.text", Some("AppIcon")),
            Some((
                "AppIcon.icns",
                b"just some text, not an icon file at all".to_vec(),
            )),
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            // A link to a bundle in one of the folders: the same bundle.
            symlink(apps_dir.join("Notes.app"), system.join("Notes.app")).unwrap();
            // A link that leads out of the folders is not followed.
            let elsewhere = bundle(
                &outside,
                "Elsewhere.app",
                &info("com.example.elsewhere", None),
                None,
            );
            symlink(&elsewhere, apps_dir.join("Elsewhere.app")).unwrap();
            // An icon file that is a link out of the bundle.
            let linked = bundle(
                &apps_dir,
                "Linked.app",
                &info("com.example.linked", Some("AppIcon")),
                None,
            );
            symlink(
                outside.join("secret.icns"),
                linked
                    .join("Contents")
                    .join("Resources")
                    .join("AppIcon.icns"),
            )
            .unwrap();
            // A link to nowhere.
            symlink(dir.path().join("gone.app"), apps_dir.join("Gone.app")).unwrap();
            // An Info.plist that is a link out of the bundle.
            let borrowed = apps_dir.join("Borrowed.app").join("Contents");
            fs::create_dir_all(&borrowed).unwrap();
            symlink(
                outside
                    .join("Elsewhere.app")
                    .join("Contents")
                    .join("Info.plist"),
                borrowed.join("Info.plist"),
            )
            .unwrap();
        }

        let found = installed_in(&[apps_dir.clone(), system.clone(), dir.path().join("missing")]);
        let mut want = vec![
            (
                "Cafe".to_string(),
                "com.example.cafe-notes".to_string(),
                false,
            ),
            ("Notes".to_string(), "com.example.Notes".to_string(), true),
            (
                "Notes Copy".to_string(),
                "com.example.Notes".to_string(),
                false,
            ),
            ("Reach".to_string(), "com.example.reach".to_string(), false),
            ("Text".to_string(), "com.example.text".to_string(), false),
            ("Tool".to_string(), "com.example.tool".to_string(), true),
        ];
        if cfg!(unix) {
            want.insert(
                1,
                (
                    "Linked".to_string(),
                    "com.example.linked".to_string(),
                    false,
                ),
            );
        }
        assert_eq!(names(&found), want);

        let by = |name: &str| found.iter().find(|a| a.name == name).unwrap();
        assert_eq!(
            icon_png(by("Notes")),
            Some(small),
            "the 64 pixel picture is the one handed on"
        );
        assert_eq!(
            icon_png(by("Tool")),
            Some(big),
            "an entry that is no PNG is passed over"
        );
        assert_eq!(icon_png(by("Reach")), None);
        assert_eq!(icon_png(by("Text")), None);
        assert!(by("Notes").path.ends_with("Applications/Notes.app"));
    }

    #[test]
    fn a_picture_is_a_png_of_a_sane_size_or_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_path_buf();
        let make = |name: &str, data: Vec<u8>| {
            bundle(
                &folder,
                &format!("{name}.app"),
                &info(&format!("com.example.{name}"), Some("I")),
                Some(("I.icns", data)),
            );
        };
        make("huge", icns(&[(b"ic12", png(5000, 300))]));
        make("tiny", icns(&[(b"ic12", png(8, 300))]));
        make(
            "heavy",
            icns(&[
                (b"ic07", png(128, MAX_ICON as usize + 1)),
                (b"icp5", png(32, 200)),
            ]),
        );
        make(
            "unknown",
            icns(&[(b"TOC ", png(64, 300)), (b"zzzz", png(64, 300))]),
        );
        // The file says it holds more than it does, and an entry that
        // claims to run past the end.
        let mut cut = icns(&[(b"ic12", png(64, 300))]);
        cut.truncate(100);
        make("cut", cut);
        let mut lying = icns(&[(b"ic07", png(128, 300))]);
        lying[12..16].copy_from_slice(&u32::MAX.to_be_bytes());
        make("lying", lying);
        let mut zero = icns(&[(b"ic07", png(128, 300))]);
        zero[12..16].copy_from_slice(&0u32.to_be_bytes());
        make("zero", zero);
        make("empty", Vec::new());

        let found = installed_in(std::slice::from_ref(&folder));
        let pictured: Vec<&str> = found
            .iter()
            .filter(|a| a.has_icon())
            .map(|a| a.name.as_str())
            .collect();
        assert_eq!(pictured, ["heavy"], "{:?}", names(&found));
        let heavy = found.iter().find(|a| a.name == "heavy").unwrap();
        assert_eq!(
            icon_png(heavy),
            Some(png(32, 200)),
            "the picture over the size limit is passed over"
        );
        assert_eq!(found.len(), 8);
        for app in found.iter().filter(|a| a.name != "heavy") {
            assert_eq!(icon_png(app), None, "{}", app.name);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_where_a_file_should_be_is_not_read() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let fifo = |path: &Path| {
            let c = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
            // SAFETY: `c` is a valid path string for the length of the call.
            assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        };
        // Reading either pipe would wait for a writer that never comes.
        let app = dir.path().join("Pipe.app");
        fs::create_dir_all(app.join("Contents")).unwrap();
        fifo(&app.join("Contents").join("Info.plist"));
        let app = bundle(
            dir.path(),
            "Icon.app",
            &info("com.example.icon", Some("I")),
            None,
        );
        fifo(&app.join("Contents").join("Resources").join("I.icns"));
        let found = installed_in(&[dir.path().to_path_buf()]);
        assert_eq!(
            names(&found),
            [("Icon".to_string(), "com.example.icon".to_string(), false)]
        );
    }

    #[test]
    fn a_name_is_one_line_of_plain_characters() {
        assert_eq!(clean_name("  Notes  "), "Notes");
        assert_eq!(
            clean_name("Sa\u{202E}fari\u{200B}\n\tPro\u{FEFF}"),
            "Sa fari Pro"
        );
        assert_eq!(clean_name("\u{0007}\u{202A}\u{2066}"), "");
        assert_eq!(clean_name("Café Notes 2"), "Café Notes 2");
        let long = clean_name(&"é".repeat(300));
        assert_eq!(long.chars().count(), NAME_CHARS);
        // A bundle whose file name cleans to nothing is shown by its id.
        let dir = tempfile::tempdir().unwrap();
        bundle(
            dir.path(),
            "\u{200B}.app",
            &info("com.example.blank", None),
            None,
        );
        let found = installed_in(&[dir.path().to_path_buf()]);
        assert_eq!(
            names(&found),
            [(
                "com.example.blank".to_string(),
                "com.example.blank".to_string(),
                false
            )]
        );
    }

    #[test]
    fn off_macos_there_are_no_app_folders() {
        assert_eq!(app_folders().is_empty(), !cfg!(target_os = "macos"));
        assert!(installed_in(&[]).is_empty());
    }
}
