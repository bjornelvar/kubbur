//! Sets of flags in a number, for what a cell looks like, the terminal's modes and modifier keys.

macro_rules! flags {
    ($(#[$about:meta])* $name:ident: $bits:ty { $($(#[$doc:meta])* $flag:ident = $value:expr,)* }) => {
        $(#[$about])*
        #[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
        pub struct $name($bits);

        #[allow(dead_code)]
        impl $name {
            $($(#[$doc])* pub const $flag: Self = Self($value);)*

            pub const fn empty() -> Self {
                Self(0)
            }

            pub const fn is_empty(self) -> bool {
                self.0 == 0
            }

            /// All of them.
            pub const fn contains(self, flags: Self) -> bool {
                self.0 & flags.0 == flags.0
            }

            /// Any of them.
            pub const fn intersects(self, flags: Self) -> bool {
                self.0 & flags.0 != 0
            }

            pub const fn insert(&mut self, flags: Self) {
                self.0 |= flags.0;
            }

            pub const fn remove(&mut self, flags: Self) {
                self.0 &= !flags.0;
            }

            pub const fn set(&mut self, flags: Self, on: bool) {
                if on { self.insert(flags) } else { self.remove(flags) }
            }
        }

        impl std::ops::BitOrAssign for $name {
            fn bitor_assign(&mut self, other: Self) {
                self.insert(other);
            }
        }

        impl std::ops::BitOr for $name {
            type Output = Self;

            fn bitor(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }
        }
    };
}

pub(crate) use flags;
