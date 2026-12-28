//! Printing feature structures in the description syntax of [`crate::fs`].
//!
//! Shared nodes are labeled `$1`, `$2`, ... at their first occurrence.
//! Feature values that are unshared and most general are omitted.

use rustc_hash::FxHashMap;
use tfs_core::{FsDb, FsPtr, Node, Store, TypeId, ValueSpec};

/// Prints a feature structure on one line.
pub fn fs_to_string(store: &Store, fs: FsPtr) -> String {
    let mut p = Printer {
        store,
        in_degree: store.in_degrees(fs),
        labels: FxHashMap::default(),
    };
    p.node(fs)
}

/// Writes a database in the syntax read by [`crate::parse_fs_db`].
pub fn fs_db_to_string(store: &Store, db: &FsDb) -> String {
    let mut out = String::new();
    for (name, fs) in db.iter() {
        out += &string_literal(name);
        out += " := ";
        out += &fs_to_string(store, fs);
        out += ".\n";
    }
    out
}

struct Printer<'a> {
    store: &'a Store,
    in_degree: FxHashMap<u32, u32>,
    labels: FxHashMap<u32, usize>,
}

impl Printer<'_> {
    fn is_default(&self, x: FsPtr, spec: ValueSpec) -> bool {
        self.in_degree[&x.0] == 1 && self.store.is_default(x, spec)
    }

    /// The text of a node.  Iterative (with a stack of what is left to
    /// write), so that deep structures do not overflow the stack.
    fn node(&mut self, fs: FsPtr) -> String {
        enum Task {
            Text(String),
            /// A node, and whether it is a feature's value (in parentheses if
            /// it is a conjunction).
            Node(FsPtr, bool),
        }
        let ts = self.store.type_system();
        let mut out = String::new();
        let mut stack = vec![Task::Node(fs, false)];
        while let Some(task) = stack.pop() {
            let (fs, value) = match task {
                Task::Text(t) => {
                    out += &t;
                    continue;
                }
                Task::Node(fs, value) => (fs, value),
            };
            let x = self.store.id(fs);
            if let Some(&l) = self.labels.get(&x.0) {
                out += &format!("${l}");
                continue;
            }
            // the parts of the node, joined by " & " (in reverse, as the stack takes them)
            let mut parts: Vec<Vec<Task>> = Vec::new();
            let labeled = self.in_degree[&x.0] > 1;
            if labeled {
                let l = self.labels.len() + 1;
                self.labels.insert(x.0, l);
                parts.push(vec![Task::Text(format!("${l}"))]);
            }
            match self.store.node(x) {
                Node::Var(t) => {
                    if !labeled || t != TypeId::BOT {
                        parts.push(vec![Task::Text(type_name(ts.type_name(t)))]);
                    }
                }
                Node::Struct(t) => {
                    parts.push(vec![Task::Text(type_name(ts.type_name(t)))]);
                    for (i, &(f, spec)) in ts.features(t).iter().enumerate() {
                        let a = self.store.arg(x, i);
                        if self.is_default(a, spec) {
                            continue;
                        }
                        let feat = format!("{}\\", type_name(ts.feat_name(f)));
                        parts.push(vec![Task::Text(feat), Task::Node(a, true)]);
                    }
                }
                Node::List { len, .. } => {
                    let mut p = vec![Task::Text("[".into())];
                    for i in 0..len {
                        if i > 0 {
                            p.push(Task::Text(", ".into()));
                        }
                        p.push(Task::Node(self.store.list_elem(x, i), false));
                    }
                    let tail = self.store.list_tail(x);
                    if self.store.node(tail) != Node::Nil || self.in_degree[&tail.0] > 1 {
                        p.push(Task::Text(" | ".into()));
                        p.push(Task::Node(tail, false));
                    }
                    p.push(Task::Text("]".into()));
                    parts.push(p);
                }
                Node::OpenList(TypeId::BOT) => parts.push(vec![Task::Text("list".into())]),
                Node::OpenList(e) => {
                    parts.push(vec![Task::Text(format!("list({})", type_name(ts.type_name(e))))])
                }
                Node::Nil => parts.push(vec![Task::Text("[]".into())]),
                Node::String(s) => parts.push(vec![Task::Text(string_literal(self.store.string(s)))]),
                Node::Int(i) => parts.push(vec![Task::Text(i.to_string())]),
                Node::Float(f) => parts.push(vec![Task::Text(format!("{f:?}"))]),
            }
            let parens = value && parts.len() > 1;
            if parens {
                out.push('(');
                stack.push(Task::Text(")".into()));
            }
            for (k, p) in parts.into_iter().enumerate().rev() {
                stack.extend(p.into_iter().rev());
                if k > 0 {
                    stack.push(Task::Text(" & ".into()));
                }
            }
        }
        out
    }
}

fn type_name(name: &str) -> String {
    let simple = name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name != "list";
    if simple {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

fn string_literal(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out += "\\\"",
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            '\t' => out += "\\t",
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Feature structures as a graph in JSON, for programs that show them (e.g.
/// as attribute-value matrices): an array of nodes, each referred to by its
/// index, so that shared nodes are one node.  A node is one of
///
/// ```text
/// {"type": "t"}                               a type (with no features shown)
/// {"type": "t", "feats": [["F", 1], ...]}     a type and features
/// {"list": [1, 2], "tail": 3}                 a list (no "tail" if it ends with [])
/// {"type": "list", "elem": "t"}               a list of unknown length (of elements of type t)
/// {"string": "s"}, {"int": 1}, {"float": 1.5}
/// ```
///
/// As in [`fs_to_string`], unshared and most general feature values are
/// left out.
pub struct FsGraph {
    /// The JSON array of the nodes.
    pub json: String,
    index: FxHashMap<u32, usize>,
}

impl FsGraph {
    /// The index of a node in the graph (None if left out or not reachable
    /// from the roots).
    pub fn index(&self, store: &Store, fs: FsPtr) -> Option<usize> {
        self.index.get(&store.id(fs).0).copied()
    }
}

/// The nodes reachable from `roots` as an [`FsGraph`].
pub fn fs_graph_json(store: &Store, roots: &[FsPtr]) -> FsGraph {
    let in_degree = store.in_degrees_of(roots);
    let children = |x: FsPtr| shown_children(store, &in_degree, x);
    // the nodes in depth-first order from the roots
    let mut index: FxHashMap<u32, usize> = FxHashMap::default();
    let mut order = Vec::new();
    let mut stack: Vec<FsPtr> = roots.iter().rev().map(|&r| store.id(r)).collect();
    while let Some(x) = stack.pop() {
        if index.contains_key(&x.0) {
            continue;
        }
        index.insert(x.0, order.len());
        order.push(x);
        for (_, c) in children(x).into_iter().rev() {
            if !index.contains_key(&c.0) {
                stack.push(c);
            }
        }
    }
    let mut json = String::from("[");
    for (k, &x) in order.iter().enumerate() {
        if k > 0 {
            json.push(',');
        }
        node_json(store, x, &children(x), &index, &mut json);
    }
    json.push(']');
    FsGraph { json, index }
}

/// The features (None for list elements, "tail" for a list's tail) and
/// values of a node that the graph shows: not the implicit values of
/// features, nor the empty tail of a list.
fn shown_children<'a>(
    store: &'a Store,
    in_degree: &FxHashMap<u32, u32>,
    x: FsPtr,
) -> Vec<(Option<&'a str>, FsPtr)> {
    let ts = store.type_system();
    match store.node(x) {
        Node::Struct(t) => (ts.features(t).iter().enumerate())
            .map(|(i, &(f, spec))| (f, spec, store.arg(x, i)))
            .filter(|&(_, spec, a)| !(in_degree[&a.0] == 1 && store.is_default(a, spec)))
            .map(|(f, _, a)| (Some(ts.feat_name(f)), a))
            .collect(),
        Node::List { len, .. } => {
            let mut v: Vec<_> = (0..len).map(|i| (None, store.list_elem(x, i))).collect();
            let tail = store.list_tail(x);
            if store.node(tail) != Node::Nil || in_degree[&tail.0] > 1 {
                v.push((Some("tail"), tail));
            }
            v
        }
        _ => Vec::new(),
    }
}

/// Appends the JSON object of a node of the graph (its children by their
/// `index`).
fn node_json(
    store: &Store,
    x: FsPtr,
    children: &[(Option<&str>, FsPtr)],
    index: &FxHashMap<u32, usize>,
    json: &mut String,
) {
    let ts = store.type_system();
    match store.node(x) {
        Node::Var(t) => *json += &format!("{{\"type\":{}}}", json_string(ts.type_name(t))),
        Node::Struct(t) => {
            *json += &format!("{{\"type\":{},\"feats\":[", json_string(ts.type_name(t)));
            let feats: Vec<String> = (children.iter())
                .map(|&(f, a)| format!("[{},{}]", json_string(f.unwrap()), index[&a.0]))
                .collect();
            *json += &feats.join(",");
            *json += "]}";
        }
        Node::List { .. } => {
            let elems: Vec<String> = (children.iter())
                .filter(|(f, _)| f.is_none())
                .map(|(_, a)| index[&a.0].to_string())
                .collect();
            *json += &format!("{{\"list\":[{}]", elems.join(","));
            if let Some((_, t)) = children.iter().find(|(f, _)| f.is_some()) {
                *json += &format!(",\"tail\":{}", index[&t.0]);
            }
            json.push('}');
        }
        Node::OpenList(TypeId::BOT) => *json += "{\"type\":\"list\"}",
        Node::OpenList(e) => {
            *json += &format!(
                "{{\"type\":\"list\",\"elem\":{}}}",
                json_string(ts.type_name(e))
            )
        }
        Node::Nil => *json += "{\"list\":[]}",
        Node::String(s) => *json += &format!("{{\"string\":{}}}", json_string(store.string(s))),
        Node::Int(i) => *json += &format!("{{\"int\":{i}}}"),
        Node::Float(f) if f.is_finite() => *json += &format!("{{\"float\":{f:?}}}"),
        Node::Float(f) => *json += &format!("{{\"string\":\"{f}\"}}"),
    }
}

/// A JSON string literal.
pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out += "\\\"",
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            '\r' => out += "\\r",
            '\t' => out += "\\t",
            c if (c as u32) < 0x20 => out += &format!("\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
