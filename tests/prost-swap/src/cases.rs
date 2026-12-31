//! The types under test and the settings of a run.

use crate::check::{Case, compare, frames, same_encoding};
use crate::{hashed, ordered};

macro_rules! cases {
    ($($package:literal $module:ident { $($name:literal $($path:ident)::+,)+ })+) => {
        /// Every message of the schemas, in both variants.
        pub const CASES: &[Case] = &[$($(
            Case {
                name: concat!($package, ".", $name),
                variant: "HashMap",
                check: compare::<
                    hashed::$module::$($path)::+,
                    ordered::$module::$($path)::+,
                >,
                frames: frames::<hashed::$module::$($path)::+>,
            },
            Case {
                name: concat!($package, ".", $name),
                variant: "BTreeMap",
                check: compare::<
                    ordered::$module::$($path)::+,
                    ordered::$module::$($path)::+,
                >,
                frames: frames::<ordered::$module::$($path)::+>,
            },
        )+)+];

        /// Encodes the default value of every type both ways.
        pub fn default_values() -> Result<(), String> {
            $($(
                same_encoding(&hashed::$module::$($path)::+::default())?;
                same_encoding(&ordered::$module::$($path)::+::default())?;
            )+)+
            Ok(())
        }
    };
}

cases! {
    "swap.v1" swap {
        "Empty" Empty,
        "Small" Small,
        "Singular" Singular,
        "Explicit" Explicit,
        "Packed" Packed,
        "Unpacked" Unpacked,
        "Maps" Maps,
        "Choice" Choice,
        "Tree" Tree,
        "Boxed" Boxed,
        "Numbers" Numbers,
        "Names" Names,
        "Option" Option,
        "Vec" Vec,
        "String" String,
        "Box" Box,
        "Default" Default,
        "Result" Result,
        "Bytes" Bytes,
        "WellKnown" WellKnown,
        "Foreign" Foreign,
        "Everything" Everything,
        "Everything.Inner" everything::Inner,
        "Many" Many,
    }
    "legacy.v1" legacy {
        "Required" Required,
        "Required.Inner" required::Inner,
        "Defaults" Defaults,
        "Lists" Lists,
        "Groups" Groups,
        "Groups.One" groups::One,
        "Groups.One.Deep" groups::one::Deep,
        "Groups.Many" groups::Many,
        "Groups.Must" groups::Must,
        "Groups.Picked" groups::Picked,
        "Groups.Far" groups::Far,
    }
    "records" records {
        "Page" Page,
        "Record" Record,
        "Stamp" Stamp,
        "Price" Price,
    }
    "cases" cases {
        "Empty" Empty,
        "Id" Id,
        "Scalars" Scalars,
        "Name" Name,
        "Blob" Blob,
        "Meta" Meta,
        "Envelope" Envelope,
        "Node" Node,
        "Ids" Ids,
        "Tags" Tags,
        "Headers" Headers,
        "Result" Result,
        "Rpc" Rpc,
    }
}

fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |value| {
        value
            .parse()
            .unwrap_or_else(|_| panic!("{name} must be a number"))
    })
}

/// Inputs for each type in one test, from `PROST_SWAP_ROUNDS`.
pub fn rounds() -> u64 {
    setting("PROST_SWAP_ROUNDS", 60)
}

/// Changes every random input, from `PROST_SWAP_SEED`.
pub fn seed() -> u64 {
    setting("PROST_SWAP_SEED", 0)
}
