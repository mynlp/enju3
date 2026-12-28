//! 64-bit cells, the unit of feature structure storage.
//!
//! The low 4 bits are a tag and the upper 60 bits a payload.  A node is
//! identified by the address of the cell that holds its content; argument
//! and list element slots hold either a `Ref` to another node or the content
//! of an atomic node inline.

use crate::types::{TypeId, TypeSystem};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Cell(u64);

const TAG_REF: u64 = 0;
const TAG_VAR: u64 = 1;
const TAG_STRUCT: u64 = 2;
const TAG_LIST: u64 = 3;
const TAG_OPEN_LIST: u64 = 4;
const TAG_NIL: u64 = 5;
const TAG_STRING: u64 = 6;
const TAG_INT: u64 = 7;
const TAG_FLOAT: u64 = 8;

/// Largest number of elements in one list header.
pub const MAX_LIST_LEN: u32 = (1 << 28) - 1;
/// Range of integer values.
pub const MIN_INT: i64 = -(1 << 59);
pub const MAX_INT: i64 = (1 << 59) - 1;

/// Decoded content of a cell.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// Reference to the node at the address.
    Ref(u32),
    /// Node of the type whose features are not expanded; every feature has
    /// the most general value allowed by its appropriateness.
    Var(TypeId),
    /// Header of a node of the type, followed by one argument slot per
    /// appropriate feature (in the order of [`crate::TypeSystem::features`]).
    Struct(TypeId),
    /// Header of a list with element type and number of elements, followed
    /// by the element slots and one tail slot.
    List(TypeId, u32),
    /// List of unknown length with element type.
    OpenList(TypeId),
    /// Empty list (also: a closed tail).
    Nil,
    /// String value (symbol id).
    String(u32),
    Int(i64),
    Float(f32),
}

impl Kind {
    /// The type of the node of the cell: lists have type `list` and atoms
    /// their data type.
    #[inline]
    pub fn type_id(self) -> TypeId {
        match self {
            Kind::Var(t) | Kind::Struct(t) => t,
            Kind::List(..) | Kind::OpenList(_) | Kind::Nil => TypeId::LIST,
            Kind::String(_) => TypeId::STRING,
            Kind::Int(_) => TypeId::INTEGER,
            Kind::Float(_) => TypeId::FLOAT,
            Kind::Ref(_) => unreachable!("the type of a reference"),
        }
    }

    /// The number of argument slots after the cell: the features of a
    /// `Struct`, the elements and the tail of a `List`; none for the others.
    #[inline]
    pub fn slot_count(self, ts: &TypeSystem) -> u32 {
        match self {
            Kind::Struct(t) => ts.features(t).len() as u32,
            Kind::List(_, n) => n + 1,
            _ => 0,
        }
    }
}

impl Cell {
    #[inline]
    fn new(tag: u64, payload: u64) -> Cell {
        Cell(tag | payload << 4)
    }

    #[inline]
    pub fn reference(addr: u32) -> Cell {
        Cell::new(TAG_REF, addr as u64)
    }

    #[inline]
    pub fn var(t: TypeId) -> Cell {
        Cell::new(TAG_VAR, t.0 as u64)
    }

    #[inline]
    pub fn structure(t: TypeId) -> Cell {
        Cell::new(TAG_STRUCT, t.0 as u64)
    }

    #[inline]
    pub fn list(elem: TypeId, len: u32) -> Cell {
        assert!(len <= MAX_LIST_LEN, "list too long");
        Cell::new(TAG_LIST, elem.0 as u64 | (len as u64) << 32)
    }

    #[inline]
    pub fn open_list(elem: TypeId) -> Cell {
        Cell::new(TAG_OPEN_LIST, elem.0 as u64)
    }

    #[inline]
    pub fn nil() -> Cell {
        Cell::new(TAG_NIL, 0)
    }

    #[inline]
    pub fn string(sym: u32) -> Cell {
        Cell::new(TAG_STRING, sym as u64)
    }

    /// Integer cell, or `None` outside `MIN_INT..=MAX_INT`.
    #[inline]
    pub fn int(v: i64) -> Option<Cell> {
        (MIN_INT..=MAX_INT)
            .contains(&v)
            .then(|| Cell::new(TAG_INT, (v as u64) & ((1 << 60) - 1)))
    }

    /// Float cell (single precision).
    #[inline]
    pub fn float(v: f32) -> Cell {
        Cell::new(TAG_FLOAT, v.to_bits() as u64)
    }

    #[inline]
    pub fn kind(self) -> Kind {
        let p = self.0 >> 4;
        match self.0 & 0xF {
            TAG_REF => Kind::Ref(p as u32),
            TAG_VAR => Kind::Var(TypeId(p as u32)),
            TAG_STRUCT => Kind::Struct(TypeId(p as u32)),
            TAG_LIST => Kind::List(TypeId(p as u32), (p >> 32) as u32),
            TAG_OPEN_LIST => Kind::OpenList(TypeId(p as u32)),
            TAG_NIL => Kind::Nil,
            TAG_STRING => Kind::String(p as u32),
            TAG_INT => Kind::Int(((p << 4) as i64) >> 4),
            TAG_FLOAT => Kind::Float(f32::from_bits(p as u32)),
            t => unreachable!("invalid cell tag {t}"),
        }
    }

    #[inline]
    pub fn is_ref(self) -> bool {
        self.0 & 0xF == TAG_REF
    }

    pub fn raw(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let t = TypeId(12345);
        assert_eq!(Cell::reference(u32::MAX).kind(), Kind::Ref(u32::MAX));
        assert_eq!(Cell::var(t).kind(), Kind::Var(t));
        assert_eq!(Cell::structure(t).kind(), Kind::Struct(t));
        assert_eq!(
            Cell::list(t, MAX_LIST_LEN).kind(),
            Kind::List(t, MAX_LIST_LEN)
        );
        assert_eq!(Cell::open_list(t).kind(), Kind::OpenList(t));
        assert_eq!(Cell::nil().kind(), Kind::Nil);
        assert_eq!(Cell::string(7).kind(), Kind::String(7));
        for v in [0, 1, -1, MIN_INT, MAX_INT] {
            assert_eq!(Cell::int(v).unwrap().kind(), Kind::Int(v));
        }
        assert!(Cell::int(MAX_INT + 1).is_none());
        assert!(Cell::int(MIN_INT - 1).is_none());
        for v in [0.0, -1.5, 0.1, 1e30] {
            assert_eq!(Cell::float(v).kind(), Kind::Float(v));
        }
    }
}
