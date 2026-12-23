use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

const QUOTES: &[(&str, &str)] = &[
    (
        "Simplicity is prerequisite for reliability.",
        "Edsger W. Dijkstra",
    ),
    (
        "Premature optimization is the root of all evil.",
        "Donald Knuth",
    ),
    ("Talk is cheap. Show me the code.", "Linus Torvalds"),
    ("Make it work, make it right, make it fast.", "Kent Beck"),
    (
        "Programs must be written for people to read.",
        "Harold Abelson",
    ),
    (
        "Simplicity is the ultimate sophistication.",
        "Leonardo da Vinci",
    ),
    (
        "The best way to predict the future is to invent it.",
        "Alan Kay",
    ),
    (
        "Any sufficiently advanced technology is indistinguishable from magic.",
        "Arthur C. Clarke",
    ),
    (
        "First, solve the problem. Then, write the code.",
        "John Johnson",
    ),
    ("Deleted code is debugged code.", "Jeff Sickel"),
];

fn pick_index(len: usize) -> usize {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(0);
    nanos % len.max(1)
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let (text, author) = QUOTES[pick_index(QUOTES.len())];
    Some(build(text, author))
}

pub fn collect_with_file(path: Option<&str>) -> Option<(String, HashMap<String, String>)> {
    let path = match path {
        Some(p) => p,
        None => return collect(),
    };
    let content = std::fs::read_to_string(path).ok()?;
    let mut entries: Vec<(String, String)> = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (text, author) = if let Some((t, a)) = line.split_once('|') {
            (t.trim(), a.trim())
        } else if let Some((t, a)) = line.rsplit_once(" — ") {
            (t.trim(), a.trim())
        } else {
            (line, "")
        };
        entries.push((text.to_string(), author.to_string()));
    }
    if entries.is_empty() {
        return None;
    }
    let (text, author) = &entries[pick_index(entries.len())];
    Some(build(text, author))
}

fn build(text: &str, author: &str) -> (String, HashMap<String, String>) {
    let mut vars = HashMap::with_capacity(4);
    vars.insert("quote".to_string(), text.to_string());
    vars.insert("q".to_string(), text.to_string());
    vars.insert("author".to_string(), author.to_string());
    vars.insert("a".to_string(), author.to_string());
    let display = if author.is_empty() {
        format!("\"{}\"", text)
    } else {
        format!("\"{}\" — {}", text, author)
    };
    (display, vars)
}
