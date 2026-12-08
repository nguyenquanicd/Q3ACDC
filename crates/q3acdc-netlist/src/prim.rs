//! Built-in primitive library `q3_*` (spec §4.3).

use crate::ast::Dir;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrimKind {
    Tie0,
    Tie1,
    Buf,
    Inv,
    And,
    Or,
    Xor,
    Nand,
    Nor,
    Xnor,
    /// Y = S ? B : A
    Mux2,
    ClkMux2,
    /// `neg`: falling edge. Optional async reset/set (active low), optional enable.
    Dff {
        neg: bool,
        rst: bool,
        set: bool,
        en: bool,
    },
    Latch {
        active_low: bool,
    },
    Icg,
    /// Library synchronizer, N given by parameter.
    Sync,
}

#[derive(Clone, Debug)]
pub struct PrimDef {
    pub name: &'static str,
    pub kind: PrimKind,
    pub pins: &'static [(&'static str, Dir)],
}

use Dir::{Input as I, Output as O};

const fn d(name: &'static str, kind: PrimKind, pins: &'static [(&'static str, Dir)]) -> PrimDef {
    PrimDef { name, kind, pins }
}

static PRIMS: &[PrimDef] = &[
    d("q3_tie0", PrimKind::Tie0, &[("Y", O)]),
    d("q3_tie1", PrimKind::Tie1, &[("Y", O)]),
    d("q3_buf", PrimKind::Buf, &[("A", I), ("Y", O)]),
    d("q3_inv", PrimKind::Inv, &[("A", I), ("Y", O)]),
    d("q3_and2", PrimKind::And, &[("A", I), ("B", I), ("Y", O)]),
    d("q3_or2", PrimKind::Or, &[("A", I), ("B", I), ("Y", O)]),
    d("q3_xor2", PrimKind::Xor, &[("A", I), ("B", I), ("Y", O)]),
    d("q3_nand2", PrimKind::Nand, &[("A", I), ("B", I), ("Y", O)]),
    d("q3_nor2", PrimKind::Nor, &[("A", I), ("B", I), ("Y", O)]),
    d("q3_xnor2", PrimKind::Xnor, &[("A", I), ("B", I), ("Y", O)]),
    d(
        "q3_and3",
        PrimKind::And,
        &[("A", I), ("B", I), ("C", I), ("Y", O)],
    ),
    d(
        "q3_or3",
        PrimKind::Or,
        &[("A", I), ("B", I), ("C", I), ("Y", O)],
    ),
    d(
        "q3_and4",
        PrimKind::And,
        &[("A", I), ("B", I), ("C", I), ("D", I), ("Y", O)],
    ),
    d(
        "q3_or4",
        PrimKind::Or,
        &[("A", I), ("B", I), ("C", I), ("D", I), ("Y", O)],
    ),
    d(
        "q3_mux2",
        PrimKind::Mux2,
        &[("A", I), ("B", I), ("S", I), ("Y", O)],
    ),
    d(
        "q3_clkmux2",
        PrimKind::ClkMux2,
        &[("A", I), ("B", I), ("S", I), ("Y", O)],
    ),
    d(
        "q3_dff",
        PrimKind::Dff {
            neg: false,
            rst: false,
            set: false,
            en: false,
        },
        &[("CK", I), ("D", I), ("Q", O)],
    ),
    d(
        "q3_dffn",
        PrimKind::Dff {
            neg: true,
            rst: false,
            set: false,
            en: false,
        },
        &[("CKN", I), ("D", I), ("Q", O)],
    ),
    d(
        "q3_dffr",
        PrimKind::Dff {
            neg: false,
            rst: true,
            set: false,
            en: false,
        },
        &[("CK", I), ("D", I), ("RN", I), ("Q", O)],
    ),
    d(
        "q3_dffs",
        PrimKind::Dff {
            neg: false,
            rst: false,
            set: true,
            en: false,
        },
        &[("CK", I), ("D", I), ("SN", I), ("Q", O)],
    ),
    d(
        "q3_dffrs",
        PrimKind::Dff {
            neg: false,
            rst: true,
            set: true,
            en: false,
        },
        &[("CK", I), ("D", I), ("RN", I), ("SN", I), ("Q", O)],
    ),
    d(
        "q3_dffe",
        PrimKind::Dff {
            neg: false,
            rst: false,
            set: false,
            en: true,
        },
        &[("CK", I), ("D", I), ("E", I), ("Q", O)],
    ),
    d(
        "q3_dffre",
        PrimKind::Dff {
            neg: false,
            rst: true,
            set: false,
            en: true,
        },
        &[("CK", I), ("D", I), ("E", I), ("RN", I), ("Q", O)],
    ),
    // Remaining flop variants `q3_dff[n][r][s][e]` (superset of spec §4.3; used by RTL lowering).
    d(
        "q3_dffse",
        PrimKind::Dff {
            neg: false,
            rst: false,
            set: true,
            en: true,
        },
        &[("CK", I), ("D", I), ("E", I), ("SN", I), ("Q", O)],
    ),
    d(
        "q3_dffrse",
        PrimKind::Dff {
            neg: false,
            rst: true,
            set: true,
            en: true,
        },
        &[
            ("CK", I),
            ("D", I),
            ("E", I),
            ("RN", I),
            ("SN", I),
            ("Q", O),
        ],
    ),
    d(
        "q3_dffnr",
        PrimKind::Dff {
            neg: true,
            rst: true,
            set: false,
            en: false,
        },
        &[("CKN", I), ("D", I), ("RN", I), ("Q", O)],
    ),
    d(
        "q3_dffns",
        PrimKind::Dff {
            neg: true,
            rst: false,
            set: true,
            en: false,
        },
        &[("CKN", I), ("D", I), ("SN", I), ("Q", O)],
    ),
    d(
        "q3_dffnrs",
        PrimKind::Dff {
            neg: true,
            rst: true,
            set: true,
            en: false,
        },
        &[("CKN", I), ("D", I), ("RN", I), ("SN", I), ("Q", O)],
    ),
    d(
        "q3_dffne",
        PrimKind::Dff {
            neg: true,
            rst: false,
            set: false,
            en: true,
        },
        &[("CKN", I), ("D", I), ("E", I), ("Q", O)],
    ),
    d(
        "q3_dffnre",
        PrimKind::Dff {
            neg: true,
            rst: true,
            set: false,
            en: true,
        },
        &[("CKN", I), ("D", I), ("E", I), ("RN", I), ("Q", O)],
    ),
    d(
        "q3_dffnse",
        PrimKind::Dff {
            neg: true,
            rst: false,
            set: true,
            en: true,
        },
        &[("CKN", I), ("D", I), ("E", I), ("SN", I), ("Q", O)],
    ),
    d(
        "q3_dffnrse",
        PrimKind::Dff {
            neg: true,
            rst: true,
            set: true,
            en: true,
        },
        &[
            ("CKN", I),
            ("D", I),
            ("E", I),
            ("RN", I),
            ("SN", I),
            ("Q", O),
        ],
    ),
    d(
        "q3_latch",
        PrimKind::Latch { active_low: false },
        &[("G", I), ("D", I), ("Q", O)],
    ),
    d(
        "q3_latchn",
        PrimKind::Latch { active_low: true },
        &[("GN", I), ("D", I), ("Q", O)],
    ),
    d(
        "q3_icg",
        PrimKind::Icg,
        &[("CK", I), ("E", I), ("TE", I), ("GCK", O)],
    ),
    d(
        "q3_syncn",
        PrimKind::Sync,
        &[("CK", I), ("D", I), ("RN", I), ("Q", O)],
    ),
];

pub fn primitive(name: &str) -> Option<&'static PrimDef> {
    if !name.starts_with("q3_") {
        return None;
    }
    PRIMS.iter().find(|p| p.name == name)
}

pub fn all_primitives() -> &'static [PrimDef] {
    PRIMS
}
