//! Path syntax: features separated by `\`, each optionally followed by list
//! positions, e.g. `SYNSEM\LOCAL\CAT\VAL\COMPS[0]\LOCAL`.  A trailing `\`
//! (as in `SYNSEM\LOCAL\`) is allowed.

use std::fmt;

use tfs_core::{Step, TypeSystem};

/// A path that is not in the syntax or names an unknown feature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathError(pub String);

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PathError {}

/// The bound of list positions in paths (an open list is extended up to the
/// position).
const MAX_POSITION: u32 = 1 << 20;

pub fn parse_path(ts: &TypeSystem, src: &str) -> Result<Vec<Step>, PathError> {
    let err = |m: String| PathError(m);
    let src = src.trim();
    let src = src.strip_suffix('\\').unwrap_or(src);
    let mut steps = Vec::new();
    if src.is_empty() {
        return Ok(steps);
    }
    for seg in src.split('\\') {
        let seg = seg.trim();
        let (name, mut rest) = seg.split_at(seg.find('[').unwrap_or(seg.len()));
        // (a path may start with positions: that of an element of a list)
        if !(name.is_empty() && steps.is_empty() && !rest.is_empty()) {
            let f = ts
                .feat_id(name)
                .ok_or_else(|| err(format!("unknown feature `{name}` in path `{src}`")))?;
            steps.push(Step::Feat(f));
        }
        while !rest.is_empty() {
            let close = rest
                .find(']')
                .ok_or_else(|| err(format!("missing `]` in path `{src}`")))?;
            let k: u32 = rest[1..close]
                .trim()
                .parse()
                .map_err(|_| err(format!("invalid list position in path `{src}`")))?;
            if k >= MAX_POSITION {
                return Err(err(format!("list position {k} too large in path `{src}`")));
            }
            steps.push(Step::Elem(k));
            rest = &rest[close + 1..];
            if !rest.is_empty() && !rest.starts_with('[') {
                return Err(err(format!("unexpected `{rest}` in path `{src}`")));
            }
        }
    }
    Ok(steps)
}

/// A path in the syntax of [`parse_path`], e.g. `SYNSEM\LOCAL\CAT\VAL\COMPS[0]`.
pub fn format_path(ts: &TypeSystem, steps: &[Step]) -> String {
    let mut out = String::new();
    for s in steps {
        match s {
            Step::Feat(f) => {
                if !out.is_empty() {
                    out.push('\\');
                }
                out.push_str(ts.feat_name(*f));
            }
            Step::Elem(k) => out.push_str(&format!("[{k}]")),
        }
    }
    out
}
