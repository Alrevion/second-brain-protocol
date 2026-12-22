//! Strict frontmatter parser (ported from the former suite).

use sb::frontmatter::{as_list, parse};
use serde_json::{json, Value};

fn meta_of(text: &str) -> Value {
    parse(text).expect("parse should succeed").0
}

#[test]
fn inline_list_and_map() {
    let (meta, body) = parse(
        "---\n\
         type: protocol\n\
         conf: 0.7\n\
         local: true\n\
         parameters: {country: UZ, platform: eduportal.example, n: 3}\n\
         aliases: [Иван, ivan@acme.example]\n\
         tags: ['a, b', plain]\n\
         ---\n\
         # Title\n",
    )
    .unwrap();
    assert_eq!(meta["type"], "protocol");
    assert_eq!(meta["conf"], json!(0.7));
    assert_eq!(meta["local"], json!(true));
    assert_eq!(
        meta["parameters"],
        json!({"country": "UZ", "platform": "eduportal.example", "n": 3})
    );
    assert_eq!(meta["aliases"], json!(["Иван", "ivan@acme.example"]));
    assert_eq!(meta["tags"], json!(["a, b", "plain"]));
    assert_eq!(body.trim(), "# Title");
}

#[test]
fn block_list_and_block_map() {
    let meta = meta_of(
        "---\n\
         trusted_sources:\n\
         \x20 - {id: ofac, rank: 1, url: null}\n\
         \x20 - {id: eu, rank: 2, url: null}\n\
         env:\n\
         \x20 country: UZ\n\
         \x20 app: 4.12\n\
         ---\n",
    );
    assert_eq!(meta["trusted_sources"][0]["id"], "ofac");
    assert_eq!(meta["trusted_sources"][0]["url"], Value::Null);
    assert_eq!(meta["trusted_sources"][1]["rank"], json!(2));
    assert_eq!(meta["env"], json!({"country": "UZ", "app": 4.12}));
}

#[test]
fn comments_and_hashes_in_strings() {
    let meta = meta_of(
        "---\n\
         # full line comment\n\
         depth: L2   # trailing comment\n\
         url: \"https://example.com/#frag\"\n\
         title: 'a # b'\n\
         ---\n",
    );
    assert_eq!(meta["depth"], "L2");
    assert_eq!(meta["url"], "https://example.com/#frag");
    assert_eq!(meta["title"], "a # b");
}

#[test]
fn plain_markdown_is_all_body() {
    let (meta, body) = parse("Just a thought\nwith two lines\n").unwrap();
    assert_eq!(meta, json!({}));
    assert_eq!(body, "Just a thought\nwith two lines\n");
}

#[test]
fn unclosed_frontmatter_fails() {
    assert!(parse("---\ntype: seed\nno closing fence\n").is_err());
}

#[test]
fn unbalanced_inline_fails() {
    assert!(parse("---\naliases: [Иван, Петров\n---\n").is_err());
    assert!(parse("---\nparameters: {country: UZ\n---\n").is_err());
}

#[test]
fn indented_content_without_parent_fails() {
    assert!(parse("---\n  stray: value\n---\n").is_err());
}

#[test]
fn multiline_list_map_fails_loudly() {
    assert!(parse("---\ntrusted_sources:\n  - id: ofac\n    rank: 1\n---\n").is_err());
}

#[test]
fn non_key_line_fails() {
    assert!(parse("---\ntype: seed\nnot a key value line\n---\n").is_err());
}

#[test]
fn as_list_normalizes() {
    assert_eq!(as_list(None), Vec::<String>::new());
    assert_eq!(as_list(Some(&json!("x"))), vec!["x"]);
    assert_eq!(as_list(Some(&json!(["a", 1]))), vec!["a", "1"]);
}
