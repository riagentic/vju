//! The `pim` pack's formats: one registry line each, like the core
//! table's (`registry.rs`). An extension has one owner in the whole
//! registry; a format with none is named by its content alone.

#[allow(unused_imports)]
use crate::registry::{Family, Format, f};

pub const FORMATS: &[Format] = &[
    // ---- mail ----
    f("mbox", Family::Mail, "application/mbox", "Mailbox", &["mbox", "mbs"]).text(),
    f("emlx", Family::Mail, "message/x-emlx", "Apple Mail message", &["emlx"]).text(),
    f("nws", Family::Mail, "message/rfc822", "News article", &["nws"]).text(),
    f("msg", Family::Mail, "application/vnd.ms-outlook", "Outlook message", &["msg"]).kind_of("doc"),
    f("oft", Family::Mail, "application/vnd.ms-outlook", "Outlook template", &["oft"]).kind_of("doc"),
    f("tnef", Family::Mail, "application/ms-tnef", "TNEF message (winmail.dat)", &["tnef"]).sharing(&["dat"]),
    // ---- personal records, read by the mail util ----
    f("bookmarks-html", Family::Mail, "text/html", "Browser bookmarks", &[]).sharing(&["html", "htm"]).text(),
    f("bookmarks-chrome", Family::Mail, "application/json", "Chrome bookmarks", &[]).sharing(&["json", "bak"]).text(),
    f("whatsapp", Family::Mail, "text/plain", "WhatsApp chat", &[]).sharing(&["txt"]).text(),
    f("kindle-clippings", Family::Mail, "text/plain", "Kindle clippings", &[]).sharing(&["txt"]).text(),
    f("sms-backup", Family::Mail, "application/xml", "SMS backup", &[]).sharing(&["xml"]).text(),
    f("ofx", Family::Mail, "application/x-ofx", "OFX statement", &["ofx", "qfx", "qbo"]).text(),
    f("qif", Family::Mail, "application/x-qif", "QIF statement", &["qif"]).text(),
    f("camt", Family::Mail, "application/xml", "ISO 20022 bank statement", &[]).sharing(&["xml"]).text(),
    f("mt940", Family::Mail, "text/plain", "SWIFT MT940 statement", &["sta", "mt940", "mt942"]).text(),
    // ---- calendars and tasks ----
    f("vcs", Family::Ical, "text/x-vcalendar", "vCalendar 1.0", &["vcs"]),
    f("hol", Family::Ical, "text/plain", "Outlook holidays", &["hol"]),
    f("todotxt", Family::Ical, "text/plain", "todo.txt tasks", &[]).sharing(&["txt"]),
    // ---- contacts ----
    f("ldif", Family::Vcard, "text/x-ldif", "LDIF directory export", &["ldif", "ldi"]),
    f("wincontact", Family::Vcard, "text/x-ms-contact", "Windows contact", &["contact"]).kind_of("xml"),
    // ---- BitTorrent ----
    f("magnet", Family::Torrent, "text/plain", "Magnet link", &["magnet"]),
    f("fastresume", Family::Torrent, "application/x-bittorrent", "Torrent resume file", &["fastresume"]),
];

/// Whole file names that are a format of this pack: lowercase,
/// `(name, format id)`.
pub const NAMES: &[(&str, &str)] = &[
    ("winmail.dat", "tnef"),
    ("todo.txt", "todotxt"),
    ("done.txt", "todotxt"),
    ("_chat.txt", "whatsapp"),
    ("my clippings.txt", "kindle-clippings"),
];
