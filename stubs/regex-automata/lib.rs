//! Stands in for the real regex-automata, a large crate that alacritty_terminal needs for a
//! search that Kubbur does not use (it has its own, src/search.rs). Only what that search
//! mentions is here. No pattern can be built, so nothing after that can ever run, which is why
//! `DFA` has no values. If a newer alacritty_terminal does not compile with this, add what it
//! misses, or remove the `[patch]` in Cargo.toml to get the real one back.

pub enum Anchored {
    Yes,
    No,
}

pub enum MatchKind {
    All,
    LeftmostFirst,
}

pub struct Input;

impl Input {
    pub fn new(_: &[u8]) -> Self {
        Self
    }

    pub fn anchored(self, _: Anchored) -> Self {
        self
    }
}

pub mod hybrid {
    #[derive(Debug)]
    pub struct BuildError;

    impl std::fmt::Display for BuildError {
        fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("Kubbur is built without regular expressions")
        }
    }

    impl std::error::Error for BuildError {}

    pub mod dfa {
        use super::BuildError;
        use crate::{Input, MatchKind, nfa::thompson, util::syntax};

        #[derive(Clone)]
        pub struct Config;

        #[allow(clippy::new_without_default)]
        impl Config {
            pub fn new() -> Self {
                Self
            }

            pub fn minimum_cache_clear_count(self, _: Option<usize>) -> Self {
                self
            }

            pub fn minimum_bytes_per_state(self, _: Option<usize>) -> Self {
                self
            }

            pub fn match_kind(self, _: MatchKind) -> Self {
                self
            }

            pub fn get_cache_capacity(&self) -> usize {
                0
            }
        }

        pub struct Builder;

        #[allow(clippy::new_without_default)]
        impl Builder {
            pub fn new() -> Self {
                Self
            }

            pub fn configure(self, _: Config) -> Self {
                self
            }

            pub fn syntax(self, _: syntax::Config) -> Self {
                self
            }

            pub fn thompson(self, _: thompson::Config) -> Self {
                self
            }

            pub fn build(self, _: &str) -> Result<DFA, BuildError> {
                Err(BuildError)
            }
        }

        #[derive(Clone, Debug)]
        pub enum DFA {}

        #[derive(Clone, Debug)]
        pub struct Cache;

        #[derive(Clone, Copy)]
        pub struct State;

        impl DFA {
            pub fn create_cache(&self) -> Cache {
                match *self {}
            }

            pub fn get_nfa(&self) -> &thompson::NFA {
                match *self {}
            }

            pub fn start_state_forward(&self, _: &mut Cache, _: &Input) -> Result<State, BuildError> {
                match *self {}
            }

            pub fn next_state(&self, _: &mut Cache, _: State, _: u8) -> Result<State, BuildError> {
                match *self {}
            }

            pub fn next_eoi_state(&self, _: &mut Cache, _: State) -> Result<State, BuildError> {
                match *self {}
            }
        }

        impl State {
            pub fn is_match(self) -> bool {
                false
            }

            pub fn is_dead(self) -> bool {
                true
            }
        }
    }
}

pub mod nfa {
    pub mod thompson {
        #[derive(Clone)]
        pub struct Config;

        #[allow(clippy::new_without_default)]
        impl Config {
            pub fn new() -> Self {
                Self
            }

            pub fn nfa_size_limit(self, _: Option<usize>) -> Self {
                self
            }

            pub fn reverse(self, _: bool) -> Self {
                self
            }
        }

        pub struct NFA;

        impl NFA {
            pub fn has_empty(&self) -> bool {
                true
            }
        }
    }
}

pub mod util {
    pub mod syntax {
        #[derive(Clone, Copy)]
        pub struct Config;

        #[allow(clippy::new_without_default)]
        impl Config {
            pub fn new() -> Self {
                Self
            }

            pub fn case_insensitive(self, _: bool) -> Self {
                self
            }
        }
    }
}
