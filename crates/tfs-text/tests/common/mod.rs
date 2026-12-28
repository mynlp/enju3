//! Helpers shared by the integration tests.
#![allow(dead_code)]

use std::sync::Arc;

use tfs_core::{FsPtr, Store, Unifier, fs};
use tfs_text::{FsError, fs_to_string, load_type_system, parse_fs};

pub const TYPES: &str = r"
    a <- [bot].  b <- [a].  c <- [a].  d <- [b, c].  e <- [b].
    vform <- [bot].  fin <- [vform].  base <- [vform].
    s <- [bot] + [F\bot, G\a].
    t <- [s] + [H\list(a)].
    u <- [s] + [K\string, N\integer].
    v <- [t, u].
    w <- [bot] + [V\vform].
    w2 <- [w] + [V\fin].
    p <- [bot] + [L\bot, R\bot].
";

pub struct Env {
    pub store: Store,
    pub u: Unifier,
}

impl Env {
    pub fn new() -> Self {
        let ts = Arc::new(load_type_system(TYPES).unwrap());
        Env {
            store: Store::new(ts),
            u: Unifier::new(),
        }
    }

    pub fn fs(&mut self, src: &str) -> FsPtr {
        parse_fs(&mut self.store, &mut self.u, src).unwrap_or_else(|e| panic!("{src}: {e}"))
    }

    pub fn try_fs(&mut self, src: &str) -> Result<FsPtr, FsError> {
        parse_fs(&mut self.store, &mut self.u, src)
    }

    pub fn unify(&mut self, a: FsPtr, b: FsPtr) -> Option<FsPtr> {
        fs::unify(&mut self.u, &mut self.store, a, b)
    }

    pub fn show(&self, fs: FsPtr) -> String {
        fs_to_string(&self.store, fs)
    }

    /// Unifies two descriptions and prints the result.
    pub fn unify_str(&mut self, a: &str, b: &str) -> Option<String> {
        let (a, b) = (self.fs(a), self.fs(b));
        self.unify(a, b).map(|r| self.show(r))
    }
}

// ---- properties on random descriptions ----

pub struct Rng(u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len())]
    }
}

pub fn random_term(rng: &mut Rng, depth: usize) -> String {
    let leaves = [
        "bot", "a", "b", "c", "d", "e", "s", "t", "u", "v", "string", "\"x\"", "\"y\"", "1", "$X",
        "$Y", "$Z",
    ];
    if depth == 0 {
        return rng.pick(&leaves).to_string();
    }
    match rng.below(10) {
        0..=3 => {
            let f = rng.pick(&["F", "G", "H", "K", "N"]);
            format!("{f}\\{}", random_term(rng, depth - 1))
        }
        4..=5 => format!(
            "({} & {})",
            random_term(rng, depth - 1),
            random_term(rng, depth - 1)
        ),
        6 => {
            let n = rng.below(3);
            let items: Vec<String> = (0..n).map(|_| random_term(rng, depth - 1)).collect();
            match rng.below(3) {
                0 => format!("[{} | {}]", items.join(", "), random_term(rng, depth - 1))
                    .replace("[ | ", "[a | "),
                _ => format!("[{}]", items.join(", ")),
            }
        }
        _ => rng.pick(&leaves).to_string(),
    }
}

pub fn random_fss(env: &mut Env, n: usize) -> Vec<FsPtr> {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut out = Vec::new();
    while out.len() < n {
        let src = random_term(&mut rng, 4);
        if let Ok(fs) = env.try_fs(&src) {
            out.push(fs);
        }
    }
    out
}

pub fn same(env: &Env, a: Option<FsPtr>, b: Option<FsPtr>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => env.store.equivalent(a, b),
        _ => false,
    }
}
