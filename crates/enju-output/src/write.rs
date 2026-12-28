//! Writing the elements of a sentence: XML, stand-off, JSON, predicate-argument
//! relations and the signs.

use std::fmt::Write as _;

use tfs_core::{FsPtr, Store};
use tfs_text::{fs_graph_json, json_string};

use hpsg_parser::Word;

use crate::pas::Arg;
use crate::{Element, ElementKind, EnjuOutput, SentenceOutput, Text};

/// A field of the tab-separated `-d` output: a backslash, tab, line feed and
/// carriage return escaped as `\\`, `\t`, `\n` and `\r`, so that each
/// line has its fields (as in PostgreSQL's text format and "linear TSV").
fn tsv_field(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains(['\\', '\t', '\n', '\r']) {
        return s.into();
    }
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '\\' => out += "\\\\",
            '\t' => out += "\\t",
            '\n' => out += "\\n",
            '\r' => out += "\\r",
            c => out.push(c),
        }
    }
    out.into()
}

impl SentenceOutput {
    /// Stand-off format: one line `start<TAB>end<TAB>name attrs` per element
    /// (offsets in bytes from the beginning of the input, `offset` being that
    /// of this sentence), and a blank line.
    pub fn write_so(&self, out: &mut String, offset: usize, text: &Text) {
        fn element(out: &mut String, offset: usize, text: &Text, e: &Element) {
            let (s, t) = text.span(e);
            let _ = writeln!(
                out,
                "{}\t{}\t{}{}",
                offset + s,
                offset + t,
                e.kind.tag(),
                attrs(&e.attrs)
            );
            for c in &e.children {
                element(out, offset, text, c);
            }
        }
        let _ = writeln!(
            out,
            "{}\t{}\tsentence{}",
            offset,
            offset + text.text.len(),
            attrs(&self.attrs)
        );
        for tree in &self.trees {
            element(out, offset, text, tree);
        }
        out.push('\n');
    }

    /// Predicate-argument relations (`enju -d`): for each tree a line
    /// `ROOT ... head`, then one line per argument of each predicate
    /// `predicate word<TAB>type<TAB>label<TAB>argument word`, a word being
    /// `surface<TAB>base<TAB>POS<TAB>base POS<TAB>position` (`UNKNOWN` ... `-1`
    /// for an unknown argument); and a blank line.  Without a tree,
    /// `Parsing failure: status`.  A backslash, tab, line feed or carriage
    /// return in a field is written `\\`, `\t`, `\n`, `\r` (see [`tsv_field`]).
    pub fn write_dep(&self, out: &mut String, output: &EnjuOutput, words: &[Word]) {
        let base_pos = Some(&output.out.base_pos);
        let word = |a: &Arg| match a {
            Arg::Word(i) => {
                let w = &words[*i];
                let (base, pos) = (
                    w.get("base").unwrap_or_default(),
                    w.get("pos").unwrap_or_default(),
                );
                let bp = base_pos
                    .and_then(|m| m.get(pos))
                    .map_or(pos, |s| s.as_str());
                let (s, b, p, bp) = (
                    tsv_field(&w.surface),
                    tsv_field(base),
                    tsv_field(pos),
                    tsv_field(bp),
                );
                format!("{s}\t{b}\t{p}\t{bp}\t{i}")
            }
            Arg::Unknown => "UNKNOWN\tUNKNOWN\tUNKNOWN\tUNKNOWN\t-1".to_string(),
        };
        if self.trees.is_empty() {
            let _ = writeln!(out, "Parsing failure: {}", self.status);
        }
        for r in &self.relations {
            let _ = writeln!(
                out,
                "ROOT\tROOT\tROOT\tROOT\t-1\tROOT\tROOT\t{}",
                word(&r.head)
            );
            for (i, p) in &r.pas {
                let pred = word(&Arg::Word(*i));
                for (label, a) in &p.args {
                    let _ = writeln!(
                        out,
                        "{pred}\t{}\t{}\t{}",
                        p.pred,
                        label.to_uppercase(),
                        word(a)
                    );
                }
            }
        }
        out.push('\n');
    }

    /// JSON format: one line, `{"sentence": {attributes}, "text": sentence,
    /// "trees": [element]}`, an element being `{"tag": "cons", "attrs":
    /// {...}, "start": s, "end": t, "children": [element]}` or `{"tag":
    /// "tok", "attrs": {...}, "start": s, "end": t, "text": word}`, `s..t`
    /// its span in `text` in characters (Unicode code points).  The same as
    /// the XML: the XML is `text` with the elements' tags at their spans.
    pub fn write_json(&self, out: &mut String, text: &Text) {
        self.write_trees(out, text, &|_| None);
        out.push_str("}\n");
    }

    /// The signs: the JSON format (see [`Self::write_json`]) with `"sign":
    /// node` in each element that has a sign, and `"nodes": [node]`, those
    /// of [`tfs_text::fs_graph_json`] (the signs share their nodes: a
    /// phrase's sign has its daughters' signs in it).  `store` is the
    /// parser's, before it parses another sentence.
    pub fn write_signs(&self, out: &mut String, store: &Store, text: &Text) {
        let roots: Vec<FsPtr> = self.trees.iter().filter_map(|t| t.sign).collect();
        let graph = fs_graph_json(store, &roots);
        self.write_trees(out, text, &|s| graph.index(store, s));
        let _ = writeln!(out, ",\"nodes\":{}}}", graph.json);
    }

    /// The JSON object of the sentence without its closing brace, with the
    /// node of each sign by `sign`.
    fn write_trees(&self, out: &mut String, text: &Text, sign: &dyn Fn(FsPtr) -> Option<usize>) {
        fn obj(a: &[(String, String)]) -> String {
            let kv: Vec<String> = (a.iter())
                .map(|(k, v)| format!("{}:{}", json_string(k), json_string(v)))
                .collect();
            format!("{{{}}}", kv.join(","))
        }
        fn element(
            out: &mut String,
            text: &Text,
            sign: &dyn Fn(FsPtr) -> Option<usize>,
            chars: &[usize],
            e: &Element,
        ) {
            let (s, t) = text.span(e);
            let _ = write!(
                out,
                "{{\"tag\":\"{}\",\"attrs\":{},\"start\":{},\"end\":{}",
                e.kind.tag(),
                obj(&e.attrs),
                chars[s],
                chars[t]
            );
            if e.kind == ElementKind::Tok {
                let _ = write!(out, ",\"text\":{}", json_string(&text.text[s..t]));
            }
            if let Some(i) = e.sign.and_then(sign) {
                let _ = write!(out, ",\"sign\":{i}");
            }
            if e.kind == ElementKind::Cons {
                out.push_str(",\"children\":[");
                for (k, c) in e.children.iter().enumerate() {
                    if k > 0 {
                        out.push(',');
                    }
                    element(out, text, sign, chars, c);
                }
                out.push(']');
            }
            out.push('}');
        }
        // the character offset of each byte offset
        let mut chars = vec![0; text.text.len() + 1];
        for (k, (b, c)) in text.text.char_indices().enumerate() {
            chars[b..b + c.len_utf8()].fill(k);
        }
        chars[text.text.len()] = text.text.chars().count();
        let _ = write!(
            out,
            "{{\"sentence\":{},\"text\":{},\"trees\":[",
            obj(&self.attrs),
            json_string(text.text)
        );
        for (k, t) in self.trees.iter().enumerate() {
            if k > 0 {
                out.push(',');
            }
            element(out, text, sign, &chars, t);
        }
        out.push(']');
    }

    /// XML format: the sentence's text with the elements as tags, one line.
    pub fn write_xml(&self, out: &mut String, text: &Text) {
        fn element(out: &mut String, text: &Text, e: &Element) {
            let (s, t) = text.span(e);
            let _ = write!(out, "<{}{}>", e.kind.tag(), attrs(&e.attrs));
            let mut pos = s;
            for c in &e.children {
                let (cs, ct) = text.span(c);
                out.push_str(&escape(&text.text[pos..cs]));
                element(out, text, c);
                pos = ct;
            }
            out.push_str(&escape(&text.text[pos..t]));
            let _ = write!(out, "</{}>", e.kind.tag());
        }
        let _ = write!(out, "<sentence{}>", attrs(&self.attrs));
        let mut pos = 0;
        for tree in &self.trees {
            let (s, t) = text.span(tree);
            out.push_str(&escape(&text.text[pos..s]));
            element(out, text, tree);
            pos = t;
        }
        out.push_str(&escape(&text.text[pos..]));
        out.push_str("</sentence>\n");
    }
}

fn attrs(a: &[(String, String)]) -> String {
    a.iter()
        .map(|(k, v)| format!(" {k}=\"{}\"", escape_attr(v)))
        .collect()
}

/// An attribute value: a tab or a line break in it is a character reference
/// (a reader of XML takes them as spaces otherwise, and a line of the
/// stand-off format is not broken).
fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in escape(s).chars() {
        match c {
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
    out
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{attrs, tsv_field};

    #[test]
    fn attribute_values_are_escaped() {
        let a = [("base".to_string(), "a<\"b\"\tc\r\nd".to_string())];
        assert_eq!(attrs(&a), " base=\"a&lt;&quot;b&quot;&#9;c&#13;&#10;d\"");
    }

    #[test]
    fn tsv_fields_are_escaped() {
        assert_eq!(tsv_field("New York"), "New York");
        assert_eq!(tsv_field("a\tb\nc\rd\\e"), r"a\tb\nc\rd\\e");
    }
}
