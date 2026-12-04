import Foundation

/// The window Finder opens for a disk image: where it stands, how large its
/// icons are, where each one sits, and which picture lies behind them.
///
/// Finder keeps all of that in the folder's `.DS_Store`. `store()` writes the
/// bytes of that file, so an image is laid out where it is built: no Finder,
/// no mounted volume and no screen are needed, and the same layout gives the
/// same bytes on every Mac (apps/macos/scripts/build.sh --dmg, docs/mac-app.md
/// "The disk image's window").
///
/// Finder finds the picture by the volume's name and the picture's name at
/// the volume's root, not by a file number, which is why this can be written
/// before the image exists. The picture lies at the root because the root is
/// folder 2 on every volume, so the one number the record does carry is
/// always right. Seen on macOS 27.0: a record with no file number and no
/// dates is followed, and one that names another volume or another file is
/// not. While another volume of the same name is open and holds a file of
/// the picture's name, Finder shows that volume's picture in this window; an
/// image laid out on a mounted volume, with the real number and dates in
/// its record, did the same, so the name is all Finder goes by.
public struct DiskImageLayout: Equatable, Sendable {
    /// Where one icon sits: its centre, in points from the top left of the
    /// window's content. A point of the picture is a point of the window, so
    /// these are the picture's own coordinates too.
    public struct Place: Equatable, Sendable {
        public let name: String
        public let x: Int
        public let y: Int

        public init(_ name: String, x: Int, y: Int) {
            self.name = name
            self.x = x
            self.y = y
        }
    }

    /// The window on the screen, title bar included. `x` and `y` are its
    /// bottom left corner, measured from the bottom left of the screen.
    public struct Window: Equatable, Sendable {
        public let x: Int
        public let y: Int
        public let width: Int
        public let height: Int

        public init(x: Int, y: Int, width: Int, height: Int) {
            self.x = x
            self.y = y
            self.width = width
            self.height = height
        }
    }

    /// The volume's name, as `hdiutil create -volname` gives it.
    public var volume: String
    /// The picture behind the icons, a file at the volume's root, or nil for
    /// Finder's own background.
    public var background: String?
    public var window: Window
    /// The icons' edge in points.
    public var iconSize: Int
    /// The size of the names under the icons, in points.
    public var textSize: Int
    public var places: [Place]

    public init(volume: String, background: String?, window: Window, iconSize: Int, textSize: Int, places: [Place]) {
        self.volume = volume
        self.background = background
        self.window = window
        self.iconSize = iconSize
        self.textSize = textSize
        self.places = places
    }

    // MARK: - Hive.dmg

    /// The file Finder reads a folder's window from.
    public static let storeName = ".DS_Store"
    /// The name of the picture in Hive.dmg. The dot keeps it out of sight.
    public static let hivePicture = ".background.tiff"
    /// The picture's size in points (Resources/DiskImage.svg). The window's
    /// content is as wide and a title bar less tall, and the title bar's
    /// height is the showing macOS's own, so the picture is as tall as the
    /// whole window: it fills the content on every macOS, and its last
    /// rows, which hold nothing, are cut off.
    public static let hivePictureSize = (width: 660, height: 400)
    /// The app, where a person starts.
    public static let hiveApp = Place("Hive.app", x: 180, y: 168)
    /// Applications, where the arrow in the picture points.
    public static let hiveApplications = Place("Applications", x: 480, y: 168)

    /// Hive.dmg's window: the app on the left, Applications on the right, and
    /// between them the arrow the picture draws. Without a picture the two
    /// icons keep their places on Finder's own background.
    ///
    /// The two files that make the window are given places below its lower
    /// edge, so a Finder set to show hidden files does not drop them among
    /// the icons.
    public static func hive(volume: String = "Hive", picture: Bool) -> DiskImageLayout {
        var places = [hiveApp, hiveApplications, Place(storeName, x: hiveApplications.x, y: 720)]
        if picture { places.append(Place(hivePicture, x: hiveApp.x, y: 720)) }
        return DiskImageLayout(
            volume: volume,
            background: picture ? hivePicture : nil,
            window: Window(x: 300, y: 280, width: hivePictureSize.width, height: hivePictureSize.height),
            iconSize: 128,
            textSize: 13,
            places: places
        )
    }

    // MARK: - The file

    /// The bytes of the folder's `.DS_Store`.
    public func store() throws -> Data {
        try check()
        var records: [Record] = [
            Record(name: ".", code: "bwsp", kind: "blob", value: blob(Self.plist(windowSettings))),
            // Icon view, which is the view the places and the picture belong to.
            Record(name: ".", code: "icvl", kind: "type", value: Data("icnv".utf8)),
            Record(name: ".", code: "icvp", kind: "blob", value: blob(Self.plist(iconViewSettings))),
            Record(name: ".", code: "vSrn", kind: "long", value: bytes { $0.u32(1) }),
        ]
        for place in places {
            // The last eight bytes are what Finder writes for an icon that
            // was placed by hand.
            let value = bytes {
                $0.u32(UInt32(place.x))
                $0.u32(UInt32(place.y))
                $0.u32(0xFFFF_FFFF)
                $0.u32(0xFFFF_0000)
            }
            records.append(Record(name: place.name, code: "Iloc", kind: "blob", value: blob(value)))
        }
        // Finder looks a record up by name, then by code, and expects them in
        // that order. Names compare without regard to case.
        records.sort { a, b in
            let left = Array(a.name.lowercased().utf16), right = Array(b.name.lowercased().utf16)
            if left != right { return left.lexicographicallyPrecedes(right) }
            return Array(a.code.utf8).lexicographicallyPrecedes(Array(b.code.utf8))
        }
        var node = Bytes()
        node.u32(0) // a leaf: no node below this one
        node.u32(UInt32(records.count))
        for record in records {
            node.u32(UInt32(record.name.utf16.count))
            node.utf16(record.name)
            node.ascii(record.code)
            node.ascii(record.kind)
            node.raw(record.value)
        }
        guard node.data.count <= Self.page else { throw DiskImageLayoutError.tooLarge(node.data.count) }
        return Self.container(node: node.data, records: records.count)
    }

    /// The page a node of the file's tree fills. Everything a disk image's
    /// window needs is a fraction of one page.
    static let page = 4096

    private struct Record {
        let name: String
        let code: String
        let kind: String
        let value: Data
    }

    private func check() throws {
        guard window.width > 0, window.height > 0 else { throw DiskImageLayoutError.window }
        guard iconSize >= 16, iconSize <= 512 else { throw DiskImageLayoutError.iconSize(iconSize) }
        guard textSize >= 10, textSize <= 16 else { throw DiskImageLayoutError.textSize(textSize) }
        guard Self.plain(volume, limit: 27) else { throw DiskImageLayoutError.volume(volume) }
        if let background, !Self.plain(background, limit: 63) { throw DiskImageLayoutError.picture(background) }
        var seen = Set<String>()
        for place in places {
            guard !place.name.isEmpty, place.name != ".", !place.name.contains("/"), place.x >= 0, place.y >= 0 else {
                throw DiskImageLayoutError.place(place.name)
            }
            guard seen.insert(place.name.lowercased()).inserted else { throw DiskImageLayoutError.placedTwice(place.name) }
        }
    }

    /// The two names in the record that points at the picture have a fixed
    /// width there and one byte a letter.
    private static func plain(_ name: String, limit: Int) -> Bool {
        let letters = name.utf8
        return !letters.isEmpty && letters.count <= limit
            && letters.allSatisfy { $0 >= 0x20 && $0 < 0x7F && $0 != UInt8(ascii: "/") && $0 != UInt8(ascii: ":") }
    }

    /// The window itself: its frame, and none of the bars and panes a
    /// Finder window may carry.
    private var windowSettings: [(String, Setting)] {
        [
            ("ContainerShowSidebar", .flag(false)),
            ("PreviewPaneVisibility", .flag(false)),
            ("ShowPathbar", .flag(false)),
            ("ShowSidebar", .flag(false)),
            ("ShowStatusBar", .flag(false)),
            ("ShowTabView", .flag(false)),
            ("ShowToolbar", .flag(false)),
            ("SidebarWidth", .whole(180)),
            ("WindowBounds", .text("{{\(window.x), \(window.y)}, {\(window.width), \(window.height)}}")),
        ]
    }

    /// The icon view: icons that stay where they were put, their size, the
    /// names under them, and the background (2 is a picture, 0 Finder's own).
    private var iconViewSettings: [(String, Setting)] {
        var settings: [(String, Setting)] = [
            ("arrangeBy", .text("none")),
            ("backgroundColorBlue", .real(1)),
            ("backgroundColorGreen", .real(1)),
            ("backgroundColorRed", .real(1)),
            ("backgroundType", .whole(background == nil ? 0 : 2)),
            ("gridOffsetX", .real(0)),
            ("gridOffsetY", .real(0)),
            ("gridSpacing", .real(100)),
            ("iconSize", .real(Double(iconSize))),
            ("labelOnBottom", .flag(true)),
            ("scrollPositionX", .real(0)),
            ("scrollPositionY", .real(0)),
            ("showIconPreview", .flag(false)),
            ("showItemInfo", .flag(false)),
            ("textSize", .real(Double(textSize))),
            ("viewOptionsVersion", .whole(1)),
        ]
        if let background {
            settings.append(("backgroundImageAlias", .bytes(Self.alias(volume: volume, file: background))))
        }
        return settings
    }

    private func blob(_ value: Data) -> Data {
        bytes {
            $0.u32(UInt32(value.count))
            $0.raw(value)
        }
    }

    private func bytes(_ write: (inout Bytes) -> Void) -> Data {
        var out = Bytes()
        write(&out)
        return out.data
    }

    // MARK: - A list of settings

    /// One value of a settings list.
    enum Setting {
        case flag(Bool)
        case whole(Int)
        case real(Double)
        case text(String)
        case bytes(Data)
    }

    /// A binary property list holding one dictionary, which is how Finder
    /// keeps a window's settings. It is written here and not by Foundation
    /// so that the keys always come in the same order: Foundation writes a
    /// dictionary in the order its hashes fall, which changes from one run
    /// to the next. Keys and texts are ASCII, whole numbers are not negative.
    static func plist(_ settings: [(String, Setting)]) -> Data {
        let sorted = settings.sorted { Array($0.0.utf8).lexicographicallyPrecedes(Array($1.0.utf8)) }
        let count = sorted.count
        // Object 0 is the dictionary: its keys' numbers, then its values'.
        var dictionary = Bytes()
        dictionary.marker(0xD0, count: count)
        for index in 0 ..< count { dictionary.u8(UInt8(1 + index)) }
        for index in 0 ..< count { dictionary.u8(UInt8(1 + count + index)) }
        var objects = [dictionary.data]
        for (key, _) in sorted { objects.append(object(.text(key))) }
        for (_, value) in sorted { objects.append(object(value)) }

        var out = Bytes()
        out.ascii("bplist00")
        var offsets: [Int] = []
        for object in objects {
            offsets.append(out.data.count)
            out.raw(object)
        }
        let table = out.data.count
        for offset in offsets { out.u16(UInt16(offset)) }
        out.zeros(6)
        out.u8(2) // an offset takes two bytes
        out.u8(1) // an object's number takes one
        out.u64(UInt64(objects.count))
        out.u64(0) // the dictionary is the top
        out.u64(UInt64(table))
        return out.data
    }

    private static func object(_ value: Setting) -> Data {
        var out = Bytes()
        switch value {
        case let .flag(on):
            out.u8(on ? 0x09 : 0x08)
        case let .whole(number):
            out.whole(number)
        case let .real(number):
            out.u8(0x23)
            out.u64(number.bitPattern)
        case let .text(text):
            out.marker(0x50, count: text.utf8.count)
            out.ascii(text)
        case let .bytes(data):
            out.marker(0x40, count: data.count)
            out.raw(data)
        }
        return out.data
    }

    // MARK: - The record that points at the picture

    /// An alias record (version 2) for `file` at the root of the volume named
    /// `volume`. It names the volume, the root folder (number 2) and the
    /// file, and says where the volume is mounted. The dates and the file's
    /// own number are left at zero: they are known only once the image
    /// exists, and Finder finds the file by its name.
    static func alias(volume: String, file: String) -> Data {
        var fixed = Bytes()
        fixed.u16(2) // the record's version
        fixed.u16(0) // it points at a file, not a folder
        fixed.pascal(volume, width: 28)
        fixed.u32(0) // when the volume was made
        fixed.ascii("H+") // the volume's kind, as every tool writes it
        fixed.u16(0) // a fixed disk
        fixed.u32(2) // the folder that holds the file: the root
        fixed.pascal(file, width: 64)
        fixed.u32(0) // the file's number
        fixed.u32(0) // when the file was made
        fixed.u32(0) // its type
        fixed.u32(0) // its creator
        fixed.u16(0xFFFF) // no path from another file
        fixed.u16(0xFFFF)
        fixed.u32(0) // the volume's attributes
        fixed.u16(0) // its file system's id
        fixed.zeros(10)

        var tags = Bytes()
        func tag(_ id: UInt16, _ value: Data) {
            tags.u16(id)
            tags.u16(UInt16(value.count))
            tags.raw(value)
            if value.count % 2 == 1 { tags.zeros(1) }
        }
        func counted(_ text: String) -> Data {
            var out = Bytes()
            out.u16(UInt16(text.utf16.count))
            out.utf16(text)
            return out.data
        }
        tag(0, Data(volume.utf8)) // the folder's name: the root is named as the volume
        tag(16, Data(count: 8)) // the volume's date again, finer
        tag(17, Data(count: 8)) // the file's date again, finer
        tag(2, Data("\(volume):\(file)".utf8)) // the path, the old way
        tag(14, counted(file))
        tag(15, counted(volume))
        tag(18, Data("/\(file)".utf8)) // the path on the volume
        tag(19, Data("/Volumes/\(volume)".utf8)) // where the volume is mounted
        tags.u16(0xFFFF) // the end
        tags.u16(0)

        var record = Bytes()
        record.u32(0) // no application's own data
        record.u16(UInt16(6 + fixed.data.count + tags.data.count))
        record.raw(fixed.data)
        record.raw(tags.data)
        return record.data
    }

    // MARK: - The file around the records

    /// A `.DS_Store` is a small file system of its own: blocks whose sizes
    /// are powers of two, a root block that lists them and the free ones,
    /// and a tree of records. This one holds four blocks and a tree of one
    /// node. Offsets count from the fourth byte of the file.
    ///
    ///     0      the header, 32 bytes
    ///     32     the tree's head (root node, depth, counts, page size)
    ///     2048   the root block: the blocks, the tree's name, the free lists
    ///     4096   the tree's one node, a page
    private static func container(node: Data, records: Int) -> Data {
        let headAt = 32, rootAt = 2048, nodeAt = 4096
        // An address is a block's offset with the power of two of its size
        // in the low five bits.
        let addresses = [UInt32(rootAt | 11), UInt32(headAt | 5), UInt32(nodeAt | 12)]

        var header = Bytes()
        header.ascii("Bud1")
        header.u32(UInt32(rootAt))
        header.u32(2048)
        header.u32(UInt32(rootAt))
        // Sixteen bytes nothing reads; these are the ones a new file gets.
        header.raw(Data([0x00, 0x00, 0x10, 0x0C, 0x00, 0x00, 0x00, 0x87, 0x00, 0x00, 0x20, 0x0B, 0x00, 0x00, 0x00, 0x00]))

        var head = Bytes()
        head.u32(2) // the root node is block 2
        head.u32(0) // no levels below it
        head.u32(UInt32(records))
        head.u32(1) // one node
        head.u32(UInt32(page))

        var root = Bytes()
        root.u32(UInt32(addresses.count))
        root.u32(0)
        for index in 0 ..< 256 { root.u32(index < addresses.count ? addresses[index] : 0) }
        root.u32(1) // one name: the tree, in block 1
        root.u8(4)
        root.ascii("DSDB")
        root.u32(1)
        // The free blocks, one list for each power of two. In use are the
        // two of 32 bytes, the one of 2048 and the one of 4096, which
        // leaves one free block of every other size from 64 bytes up.
        for power in 0 ..< 32 {
            let free = (power >= 6 && power <= 10) || (power >= 13 && power <= 30)
            root.u32(free ? 1 : 0)
            if free { root.u32(UInt32(1) << UInt32(power)) }
        }

        var body = Data(count: nodeAt + page)
        body.replaceSubrange(0 ..< header.data.count, with: header.data)
        body.replaceSubrange(headAt ..< headAt + head.data.count, with: head.data)
        body.replaceSubrange(rootAt ..< rootAt + root.data.count, with: root.data)
        body.replaceSubrange(nodeAt ..< nodeAt + node.count, with: node)
        return Data([0, 0, 0, 1]) + body
    }
}

/// Why a layout cannot be written, in words for whoever builds the image.
public enum DiskImageLayoutError: Error, Equatable, CustomStringConvertible {
    case volume(String)
    case picture(String)
    case place(String)
    case placedTwice(String)
    case window
    case iconSize(Int)
    case textSize(Int)
    case tooLarge(Int)

    public var description: String {
        switch self {
        case let .volume(name):
            return "The volume name '\(name)' cannot be written into the layout: it must be 1 to 27 plain letters (ASCII, no / and no :)."
        case let .picture(name):
            return "The picture's name '\(name)' cannot be written into the layout: it must be 1 to 63 plain letters (ASCII, no / and no :), a file at the volume's root."
        case let .place(name):
            return "'\(name)' cannot be given a place: a place needs the name of something at the volume's root and a point that is not left of or above the window."
        case let .placedTwice(name):
            return "'\(name)' is given two places."
        case .window:
            return "The window needs a width and a height."
        case let .iconSize(size):
            return "Icons of \(size) points cannot be shown: Finder draws them from 16 to 512."
        case let .textSize(size):
            return "Names of \(size) points cannot be shown: Finder writes them from 10 to 16."
        case let .tooLarge(count):
            return "The layout takes \(count) bytes and one page of the file holds \(DiskImageLayout.page): give fewer icons a place."
        }
    }
}

/// Bytes in the order the file wants them: the big end first.
private struct Bytes {
    var data = Data()

    mutating func u8(_ value: UInt8) { data.append(value) }

    mutating func u16(_ value: UInt16) {
        data.append(UInt8(value >> 8))
        data.append(UInt8(value & 0xFF))
    }

    mutating func u32(_ value: UInt32) {
        u16(UInt16(value >> 16))
        u16(UInt16(value & 0xFFFF))
    }

    mutating func u64(_ value: UInt64) {
        u32(UInt32(value >> 32))
        u32(UInt32(value & 0xFFFF_FFFF))
    }

    mutating func raw(_ value: Data) { data.append(value) }

    mutating func ascii(_ text: String) { data.append(Data(text.utf8)) }

    mutating func utf16(_ text: String) {
        for unit in text.utf16 { u16(unit) }
    }

    mutating func zeros(_ count: Int) { data.append(Data(count: count)) }

    /// A length byte, the text, and zeros up to `width` bytes in all.
    mutating func pascal(_ text: String, width: Int) {
        let letters = Data(text.utf8)
        u8(UInt8(letters.count))
        raw(letters)
        zeros(width - 1 - letters.count)
    }

    /// A whole number of a property list, in the fewest bytes that hold it.
    mutating func whole(_ number: Int) {
        if number < 1 << 8 {
            u8(0x10)
            u8(UInt8(number))
        } else if number < 1 << 16 {
            u8(0x11)
            u16(UInt16(number))
        } else {
            u8(0x12)
            u32(UInt32(number))
        }
    }

    /// The first byte of a property list's text, data or dictionary: its
    /// kind and, when it fits in four bits, its length; a longer length
    /// follows as a whole number.
    mutating func marker(_ kind: UInt8, count: Int) {
        if count < 15 {
            u8(kind | UInt8(count))
        } else {
            u8(kind | 0x0F)
            whole(count)
        }
    }
}

// MARK: - The folder Hive.dmg is made from

/// What keeps a folder from being Hive.dmg's laid-out window, in words for
/// whoever builds or checks the image.
public struct DiskImageFolderProblem: Error, Equatable, CustomStringConvertible {
    public let description: String

    public init(_ description: String) {
        self.description = description
    }
}

public extension DiskImageLayout {
    /// Writes Hive.dmg's window into `folder`, the folder the image is made
    /// from: its `.DS_Store`, over the picture when the folder holds one.
    /// Returns a line that says what the window shows.
    static func layOutHive(in folder: URL, volume: String = "Hive", needPicture: Bool = false) throws -> String {
        let (layout, store) = try hive(for: folder, volume: volume, needPicture: needPicture)
        let file = folder.appendingPathComponent(storeName)
        do {
            try store.write(to: file)
        } catch {
            throw DiskImageFolderProblem("could not write \(file.path): \(error.localizedDescription)")
        }
        return layout.said
    }

    /// Says whether `folder` (the folder an image is made from, or the image
    /// mounted) carries exactly the layout `layOutHive` writes for it: the
    /// same bytes. Returns the line that says what the window shows.
    static func checkHive(in folder: URL, volume: String = "Hive", needPicture: Bool = false) throws -> String {
        let (layout, store) = try hive(for: folder, volume: volume, needPicture: needPicture)
        guard let found = try? Data(contentsOf: folder.appendingPathComponent(storeName)) else {
            throw DiskImageFolderProblem("\(folder.path) holds no \(storeName), so Finder would lay the window out by itself")
        }
        guard found == store else {
            throw DiskImageFolderProblem(
                "the \(storeName) in \(folder.path) is not the layout of a volume named \(volume) "
                    + (layout.background == nil ? "without a picture" : "over \(hivePicture)")
                    + " (\(found.count) bytes there, \(store.count) expected)"
            )
        }
        return layout.said
    }

    /// The layout for what `folder` holds: over the picture when it is there.
    /// Everything the window shows must be in the folder, since a place for
    /// a file that is missing is an icon missing from the window.
    private static func hive(for folder: URL, volume: String, needPicture: Bool) throws -> (DiskImageLayout, Data) {
        // A symbolic link counts wherever it points: Applications is one,
        // and where an image is built it may point at nothing.
        func holds(_ name: String) -> Bool {
            (try? FileManager.default.attributesOfItem(atPath: folder.appendingPathComponent(name).path)) != nil
        }
        for place in [hiveApp, hiveApplications] where !holds(place.name) {
            throw DiskImageFolderProblem("\(folder.path) holds no \(place.name), which the window shows")
        }
        let picture = holds(hivePicture)
        if needPicture, !picture {
            throw DiskImageFolderProblem("\(folder.path) holds no \(hivePicture), so the window would open without its picture")
        }
        let layout = hive(volume: volume, picture: picture)
        do {
            return (layout, try layout.store())
        } catch {
            throw DiskImageFolderProblem("\(error)")
        }
    }

    /// What the window shows, in a line.
    private var said: String {
        let shown = places.prefix(2).map { "\($0.name) at \($0.x),\($0.y)" }.joined(separator: " and ")
        let behind = background.map { "over \($0)" } ?? "on Finder's own background (no \(Self.hivePicture) in the folder)"
        return "\(shown) in a window of \(window.width) by \(window.height), \(behind)"
    }
}
