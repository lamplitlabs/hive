//! A page as an agent reads it: an outline of what is on it, one line per
//! thing, with a short name (`e12`) on everything that can be acted on.
//!
//! The outline is built from the browser's accessibility tree - what a
//! screen reader is told - so it holds what a person perceives (a button
//! and its label, a field and its value, a heading and its level) and none
//! of the markup around it. A page of some thousand elements reads in a
//! few hundred lines.
//!
//! ```text
//! - heading "Shop" [level=1]
//! - paragraph: Pick a size and go.
//! - combobox "Size" [e1]: Small
//!   - option "Small" [e2] [selected]
//!   - option "Medium" [e3]
//! - textbox "Email" [e4]
//! - checkbox "Gift" [e5]
//! - button "Buy" [e6]
//! - link "Opens a tab" [e7] -> /tab
//! ```
//!
//! A name is kept for as long as the page is: reading again gives the same
//! element the same name, so a name read once still works after a click
//! that changed something else. A new page starts new names and never
//! hands an old one out again ([`Refs`]).

use serde_json::Value;
use std::collections::HashMap;

/// The names (`e1`, `e2`, …) of one page's elements.
#[derive(Debug, Default)]
pub struct Refs {
    next: u32,
    by_node: HashMap<i64, u32>,
    by_ref: HashMap<u32, i64>,
}

/// What a name the agent gave stands for.
#[derive(Debug, PartialEq, Eq)]
pub enum Named {
    /// The element (the browser's own id of its node).
    Node(i64),
    /// A name of a page that has been left.
    Stale,
    /// Never a name here.
    Unknown,
}

impl Refs {
    /// The name of the element `node`, a new one the first time.
    pub fn name(&mut self, node: i64) -> String {
        if let Some(n) = self.by_node.get(&node) {
            return format!("e{n}");
        }
        self.next += 1;
        self.by_node.insert(node, self.next);
        self.by_ref.insert(self.next, node);
        format!("e{}", self.next)
    }

    /// The page was left: its names stand for nothing now.
    pub fn clear(&mut self) {
        self.by_node.clear();
        self.by_ref.clear();
    }

    pub fn find(&self, name: &str) -> Named {
        let Some(n) = name
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .strip_prefix('e')
            .and_then(|n| n.parse::<u32>().ok())
        else {
            return Named::Unknown;
        };
        match self.by_ref.get(&n) {
            Some(node) => Named::Node(*node),
            None if n >= 1 && n <= self.next => Named::Stale,
            None => Named::Unknown,
        }
    }
}

/// One line of an outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub depth: usize,
    pub text: String,
    /// The line's own name, when it has one.
    pub name: String,
}

/// Roles that say nothing by themselves: their children stand in their place.
const THROUGH: &[&str] = &[
    "none",
    "generic",
    "presentation",
    "LabelText",
    "MenuListPopup",
    "Section",
    "group",
    "RootWebArea",
    "Iframe",
    "IframePresentational",
    "LayoutTable",
    "LayoutTableRow",
    "LayoutTableCell",
    "Pre",
    "Abbr",
    "Ruby",
    "DescriptionListDetail",
    "Legend",
];

/// Roles that are never shown, nor what is under them.
const DROPPED: &[&str] = &["InlineTextBox", "LineBreak", "ListMarker"];

/// Roles that can be acted on even when the page does not say they take
/// the focus.
const ACTED_ON: &[&str] = &[
    "button",
    "link",
    "textbox",
    "searchbox",
    "combobox",
    "listbox",
    "checkbox",
    "radio",
    "switch",
    "slider",
    "spinbutton",
    "option",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "tab",
    "treeitem",
    "PopUpButton",
    "ColorWell",
    "DisclosureTriangle",
    "Date",
    "DateTime",
    "InputTime",
];

/// Roles whose value is what matters and whose inside repeats it.
const VALUE_ONLY: &[&str] = &[
    "textbox",
    "searchbox",
    "slider",
    "spinbutton",
    "ColorWell",
    "Date",
    "DateTime",
    "InputTime",
];

const NAME_MAX: usize = 160;
const TEXT_MAX: usize = 400;
const LINK_MAX: usize = 100;

fn text_of(node: &Value, field: &str) -> String {
    match node.get(field).and_then(|v| v.get("value")) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn property(node: &Value, name: &str) -> Option<String> {
    node.get("properties")?
        .as_array()?
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|p| match p.get("value")?.get("value")? {
            Value::String(s) => Some(s.clone()),
            Value::Bool(b) => Some(b.to_string()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
}

fn id_of(node: &Value) -> String {
    match node.get("nodeId") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// White space folded to single spaces, ends trimmed.
pub fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

struct Tree<'a> {
    nodes: HashMap<String, &'a Value>,
}

impl<'a> Tree<'a> {
    fn children(&self, node: &Value) -> Vec<&'a Value> {
        node.get("childIds")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|id| match id {
                Value::String(s) => self.nodes.get(s.as_str()).copied(),
                Value::Number(n) => self.nodes.get(n.to_string().as_str()).copied(),
                _ => None,
            })
            .collect()
    }

    /// Every word under `node`, as a person reads it.
    fn words(&self, node: &Value, out: &mut String, budget: &mut usize) {
        if *budget == 0 {
            return;
        }
        let role = text_of(node, "role");
        if DROPPED.contains(&role.as_str()) {
            return;
        }
        if role == "StaticText" {
            let t = text_of(node, "name");
            *budget = budget.saturating_sub(t.len());
            out.push_str(&t);
            return;
        }
        for child in self.children(node) {
            self.words(child, out, budget);
        }
    }

    fn walk(&self, node: &Value, depth: usize, refs: &mut Refs, out: &mut Vec<Line>) {
        let role = text_of(node, "role");
        if DROPPED.contains(&role.as_str()) {
            return;
        }
        let ignored = node.get("ignored").and_then(Value::as_bool) == Some(true);
        let name = squeeze(&text_of(node, "name"));
        let focusable = property(node, "focusable").as_deref() == Some("true");
        let acted_on =
            !ignored && role != "RootWebArea" && (ACTED_ON.contains(&role.as_str()) || focusable);
        if role == "StaticText" {
            if !name.is_empty() {
                out.push(Line {
                    depth,
                    text: format!("- text: {}", cut(&name, TEXT_MAX)),
                    name: String::new(),
                });
            }
            return;
        }
        let through = ignored
            || (THROUGH.contains(&role.as_str())
                && !acted_on
                && (name.is_empty() || role == "RootWebArea"));
        if through {
            for child in self.children(node) {
                self.walk(child, depth, refs, out);
            }
            return;
        }
        let mut line = format!("- {}", shown_role(&role));
        if !name.is_empty() {
            line.push_str(&format!(" {:?}", cut(&name, NAME_MAX)));
        }
        let mut own = String::new();
        if acted_on && let Some(node_id) = node.get("backendDOMNodeId").and_then(Value::as_i64) {
            own = refs.name(node_id);
            line.push_str(&format!(" [{own}]"));
        }
        for (prop, shown) in [
            ("level", "level"),
            ("checked", "checked"),
            ("pressed", "pressed"),
            ("selected", "selected"),
            ("expanded", "expanded"),
            ("disabled", "disabled"),
            ("required", "required"),
            ("readonly", "read-only"),
            ("invalid", "invalid"),
            ("focused", "focused"),
        ] {
            match property(node, prop).as_deref() {
                None | Some("false") | Some("") => {}
                Some("true") => line.push_str(&format!(" [{shown}]")),
                Some(v) if prop == "level" => line.push_str(&format!(" [level={v}]")),
                Some(v) => line.push_str(&format!(" [{shown}={v}]")),
            }
        }
        let value = squeeze(&text_of(node, "value"));
        let children = self.children(node);
        // What is written inside, when it is words alone and says more
        // than the name does.
        let mut inside = String::new();
        let mut budget = TEXT_MAX * 2;
        for child in &children {
            self.words(child, &mut inside, &mut budget);
        }
        let inside = squeeze(&inside);
        let words_only = self.words_only(&children);
        if !value.is_empty() {
            line.push_str(&format!(": {}", cut(&value, TEXT_MAX)));
        } else if words_only && !inside.is_empty() && inside != name {
            line.push_str(&format!(": {}", cut(&inside, TEXT_MAX)));
        }
        if role == "link"
            && let Some(url) = property(node, "url")
            && !url.is_empty()
        {
            line.push_str(&format!(" -> {}", cut(&url, LINK_MAX)));
        }
        out.push(Line {
            depth,
            text: line,
            name: own,
        });
        if VALUE_ONLY.contains(&role.as_str()) || words_only {
            return;
        }
        for child in children {
            self.walk(child, depth + 1, refs, out);
        }
    }

    /// Whether everything under these nodes is plain words.
    fn words_only(&self, nodes: &[&Value]) -> bool {
        nodes.iter().all(|n| {
            let role = text_of(n, "role");
            if DROPPED.contains(&role.as_str()) || role == "StaticText" {
                return true;
            }
            let ignored = n.get("ignored").and_then(Value::as_bool) == Some(true);
            let plain = ignored
                || (THROUGH.contains(&role.as_str())
                    && property(n, "focusable").as_deref() != Some("true")
                    && text_of(n, "name").trim().is_empty());
            plain && self.words_only(&self.children(n))
        })
    }
}

fn shown_role(role: &str) -> String {
    match role {
        "StaticText" => "text".to_string(),
        "PopUpButton" => "button".to_string(),
        "DisclosureTriangle" => "summary".to_string(),
        "ColorWell" => "color".to_string(),
        "InputTime" => "time".to_string(),
        "Date" | "DateTime" => "date".to_string(),
        "image" | "img" => "img".to_string(),
        other => other.to_string(),
    }
}

/// The outline of the tree `nodes` (what `Accessibility.getFullAXTree`
/// answers), naming what can be acted on from `refs`.
pub fn build(nodes: &[Value], refs: &mut Refs) -> Vec<Line> {
    let tree = Tree {
        nodes: nodes.iter().map(|n| (id_of(n), n)).collect(),
    };
    let mut out = Vec::new();
    // A root is a node no other node names as its child (the page; a
    // tree cut off above is read from where it starts).
    let mut children: std::collections::HashSet<String> = std::collections::HashSet::new();
    for n in nodes {
        for id in n
            .get("childIds")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            match id {
                Value::String(s) => children.insert(s.clone()),
                Value::Number(v) => children.insert(v.to_string()),
                _ => false,
            };
        }
    }
    let roots: Vec<&Value> = nodes
        .iter()
        .filter(|n| !children.contains(&id_of(n)))
        .collect();
    for root in roots {
        tree.walk(root, 0, refs, &mut out);
    }
    out
}

/// The lines as text, two spaces a level.
pub fn render(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .map(|l| format!("{}{}", "  ".repeat(l.depth), l.text))
        .collect()
}

/// The lines under the one named `name`, that one first; empty when no
/// line has the name.
pub fn under(lines: &[Line], name: &str) -> Vec<Line> {
    let Some(at) = lines.iter().position(|l| l.name == name) else {
        return Vec::new();
    };
    let depth = lines[at].depth;
    let mut out = vec![Line {
        depth: 0,
        ..lines[at].clone()
    }];
    for l in &lines[at + 1..] {
        if l.depth <= depth {
            break;
        }
        out.push(Line {
            depth: l.depth - depth,
            ..l.clone()
        });
    }
    out
}

/// The lines that hold `words` (case ignored), each with the lines above
/// it that say where it is.
pub fn matching(lines: &[Line], words: &str) -> Vec<Line> {
    let needle = words.to_lowercase();
    let mut keep = vec![false; lines.len()];
    for (i, l) in lines.iter().enumerate() {
        if !l.text.to_lowercase().contains(&needle) {
            continue;
        }
        keep[i] = true;
        let mut depth = l.depth;
        for j in (0..i).rev() {
            if depth == 0 {
                break;
            }
            if lines[j].depth < depth {
                keep[j] = true;
                depth = lines[j].depth;
            }
        }
    }
    lines
        .iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(l, _)| l.clone())
        .collect()
}

/// `lines` cut to about `max` bytes, with a last line that says how many
/// were left out and how to read them.
pub fn fit(lines: Vec<String>, max: usize) -> String {
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        if out.len() + line.len() + 1 > max && i > 0 {
            out.push_str(&format!(
                "… {} more lines. Read a part with ref (the lines under one element) or find (the lines that hold some words).",
                lines.len() - i
            ));
            return out;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim_end().to_string()
}

/// What changed between two readings of a page: the lines that went (`-`)
/// and the lines that came (`+`), at most `max` of them; empty when
/// nothing did.
pub fn changes(before: &[String], after: &[String], max: usize) -> String {
    let mut counts: HashMap<&str, i64> = HashMap::new();
    for l in before {
        *counts.entry(l.trim()).or_default() += 1;
    }
    let mut came = Vec::new();
    for l in after {
        let n = counts.entry(l.trim()).or_default();
        if *n > 0 {
            *n -= 1;
        } else {
            came.push(format!("+ {}", l.trim().trim_start_matches("- ")));
        }
    }
    let mut left: HashMap<&str, i64> = counts.into_iter().filter(|(_, n)| *n > 0).collect();
    let mut went = Vec::new();
    for l in before {
        if let Some(n) = left.get_mut(l.trim())
            && *n > 0
        {
            *n -= 1;
            went.push(format!("- {}", l.trim().trim_start_matches("- ")));
        }
    }
    let total = went.len() + came.len();
    if total == 0 {
        return String::new();
    }
    let mut out: Vec<String> = went.into_iter().chain(came).collect();
    if out.len() > max {
        out.truncate(max);
        out.push(format!(
            "… and {} more lines changed: read the page.",
            total - max
        ));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shop() -> Vec<Value> {
        serde_json::from_str(include_str!("fixtures/shop-ax.json")).unwrap()
    }

    #[test]
    fn a_real_page_reads_as_a_short_outline_with_names_on_what_can_be_used() {
        let mut refs = Refs::default();
        let lines = render(&build(&shop(), &mut refs));
        let want = [
            "- heading \"Shop\" [level=1]",
            "- paragraph: Pick a size and go.",
            "- text: Size",
            "- combobox \"Size\" [e1] [expanded] [focused]: Small",
            "  - option \"Small\" [e2] [selected]",
            "  - option \"Medium\" [e3]",
            "  - option \"Large\" [e4]",
            "- text: Email",
            "- textbox \"Email\" [e5]",
            "- text: Pass",
            "- textbox \"Pass\" [e6]: ••••••",
            "- checkbox \"Gift\" [e7]",
            "- button \"Buy\" [e8]",
            "- link \"Opens a tab\" [e9] -> http://localhost:3000/tab",
            "- button \"Ask\" [e10]",
            "- paragraph: The end",
        ];
        assert_eq!(lines, want, "\n{}", lines.join("\n"));
    }

    #[test]
    fn a_name_stays_with_its_element_and_a_left_page_keeps_none() {
        let mut refs = Refs::default();
        let first = render(&build(&shop(), &mut refs));
        let again = render(&build(&shop(), &mut refs));
        assert_eq!(first, again, "a second reading renamed something");
        let Named::Node(buy) = refs.find("e8") else {
            panic!("e8 is not known");
        };
        assert_eq!(buy, 9, "e8 is the Buy button's node");
        assert_eq!(refs.find("[e8]"), Named::Node(9));
        assert_eq!(refs.find("e99"), Named::Unknown);
        assert_eq!(refs.find("button"), Named::Unknown);
        refs.clear();
        assert_eq!(refs.find("e8"), Named::Stale);
        // The next page's elements never get a name the old page used.
        assert_eq!(refs.name(9), "e11");
        assert_eq!(refs.find("e11"), Named::Node(9));
    }

    fn node(id: &str, role: &str, name: &str, children: &[&str]) -> Value {
        json!({
            "nodeId": id, "ignored": false,
            "role": {"value": role}, "name": {"value": name},
            "childIds": children, "backendDOMNodeId": id.parse::<i64>().unwrap_or(0),
            "properties": [],
        })
    }

    #[test]
    fn wrappers_vanish_and_structure_that_says_something_stays() {
        let nodes = vec![
            node("1", "RootWebArea", "A title", &["2", "6"]),
            node("2", "navigation", "Main", &["3"]),
            node("3", "generic", "", &["4"]),
            node("4", "list", "", &["5"]),
            node("5", "listitem", "", &["50"]),
            node("50", "link", "Home", &["51"]),
            node("51", "StaticText", "Home", &[]),
            node("6", "generic", "", &["7", "8"]),
            node("7", "StaticText", "Loose   words\n here", &[]),
            node("8", "img", "A chart", &[]),
        ];
        let mut refs = Refs::default();
        let lines = render(&build(&nodes, &mut refs));
        assert_eq!(
            lines,
            [
                "- navigation \"Main\"",
                "  - list",
                "    - listitem",
                "      - link \"Home\" [e1]",
                "- text: Loose words here",
                "- img \"A chart\"",
            ],
            "\n{}",
            lines.join("\n")
        );
    }

    #[test]
    fn a_part_of_the_page_is_read_by_name_or_by_words() {
        let mut refs = Refs::default();
        let lines = build(&shop(), &mut refs);
        assert_eq!(
            render(&under(&lines, "e1")),
            [
                "- combobox \"Size\" [e1] [expanded] [focused]: Small",
                "  - option \"Small\" [e2] [selected]",
                "  - option \"Medium\" [e3]",
                "  - option \"Large\" [e4]",
            ]
        );
        assert!(under(&lines, "e77").is_empty());
        assert_eq!(
            render(&matching(&lines, "medium")),
            [
                "- combobox \"Size\" [e1] [expanded] [focused]: Small",
                "  - option \"Medium\" [e3]",
            ]
        );
        assert!(matching(&lines, "nothing like it").is_empty());
    }

    #[test]
    fn a_long_outline_is_cut_with_words_on_how_to_read_the_rest() {
        let lines: Vec<String> = (0..500)
            .map(|i| format!("- button \"Number {i}\" [e{i}]"))
            .collect();
        let text = fit(lines.clone(), 2000);
        assert!(text.len() < 2300, "{}", text.len());
        assert!(text.starts_with("- button \"Number 0\""));
        let last = text.lines().last().unwrap();
        assert!(
            last.contains("more lines") && last.contains("ref") && last.contains("find"),
            "{last}"
        );
        assert_eq!(fit(lines[..3].to_vec(), 2000).lines().count(), 3);
    }

    #[test]
    fn changes_name_what_went_and_what_came_and_nothing_else() {
        let before: Vec<String> = [
            "- heading \"Shop\"",
            "- button \"Buy\" [e8]",
            "  - text: 1 item",
            "- paragraph: The end",
        ]
        .map(String::from)
        .to_vec();
        let mut after = before.clone();
        after[0] = "- heading \"Bought Small\"".to_string();
        after[2] = "  - text: 2 items".to_string();
        after.push("- alert: Thank you".to_string());
        assert_eq!(
            changes(&before, &after, 40),
            "- heading \"Shop\"\n- text: 1 item\n+ heading \"Bought Small\"\n+ text: 2 items\n+ alert: Thank you"
        );
        assert_eq!(changes(&before, &before, 40), "");
        // A line that is there twice and goes once is one change.
        let twice: Vec<String> = ["- button \"Add\"", "- button \"Add\""]
            .map(String::from)
            .to_vec();
        assert_eq!(changes(&twice, &twice[..1], 40), "- button \"Add\"");
        let many: Vec<String> = (0..100).map(|i| format!("- text: {i}")).collect();
        let cut = changes(&[], &many, 10);
        assert_eq!(cut.lines().count(), 11);
        assert!(
            cut.ends_with("and 90 more lines changed: read the page."),
            "{cut}"
        );
    }
}
