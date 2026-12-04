//! The labels of the keyboard in use: `LUHAVE_EXPECT_LABELS="Q=A IntlBackslash=<"` on a French one.
#![allow(clippy::expect_used)]

#[test]
fn labels_follow_the_keyboard_layout() {
    let Ok(expected) = std::env::var("LUHAVE_EXPECT_LABELS") else {
        return;
    };
    let labels = luhave_hotkeys::key_labels();
    for pair in expected.split_whitespace() {
        let (key, label) = pair.split_once('=').expect("key=label");
        assert_eq!(labels.get(key).map(String::as_str), Some(label), "{key}");
    }
}
