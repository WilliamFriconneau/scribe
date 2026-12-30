// SPDX-License-Identifier: AGPL-3.0-only
//! The texts of the harness screens: the table is in `i18n_harness.rs`, with the
//! other texts of the application.

use serde_json::{Map, Value};

use crate::i18n::Language;

pub(crate) fn table(language: Language) -> Map<String, Value> {
    crate::i18n::harness::table(language)
}
