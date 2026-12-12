//! Each pack's own detection (`sig/<pack>.rs`), asked in the order
//! listed here after the core detector (`detect.rs`).

/// A format id and why it was named.
pub type Hit = (&'static str, &'static str);

macro_rules! packs {
    ($($pack:ident),*) => {
        $(pub mod $pack;)*

        /// The first pack that knows the signature.
        pub fn magic(head: &[u8]) -> Option<Hit> {
            None$(.or_else(|| $pack::magic(head)))*
        }

        /// The first pack that knows a kind of the core's `id`.
        pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
            None$(.or_else(|| $pack::refine(id, head)))*
        }

        /// The first pack that knows a ZIP by its members.
        pub fn zip(names: &[&str], mimetype: &[u8]) -> Option<Hit> {
            None$(.or_else(|| $pack::zip(names, mimetype)))*
        }

        /// The first pack that knows a text by its content.
        pub fn text(text: &str) -> Option<(Hit, bool)> {
            None$(.or_else(|| $pack::text(text)))*
        }
    };
}

packs!(text, office, img, media, archive, data, sci, cad, bin, game, sec, pim);
