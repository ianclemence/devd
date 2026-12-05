//! Property tests for the identities the harness decides with: the hash that
//! says an approval matches the call it was granted for, and the hash that
//! scopes an idempotency key.
//!
//! Both are compared as strings in the database. If two different argument
//! objects hash the same, an approval for one call authorises another; if the
//! same object hashes differently, a retry refuses its own single-use key.
//! These are checked over generated objects rather than over the examples a
//! person thought of, and the generator is a small deterministic xorshift so a
//! failure reproduces on every machine.

use devd_core::merge3::{Inserts, Merged, merge};
use devd_core::util::args_identity;
use serde_json::{json, Map, Value};

/// A fast deterministic generator. Not for cryptographic use; only for test input.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn scalar(rng: &mut Rng) -> Value {
    match rng.below(6) {
        0 => Value::Null,
        1 => json!(rng.below(2) == 0),
        2 => json!(rng.next() as i64),
        3 => json!((rng.next() % 10_000) as f64 / 7.0),
        4 => json!(((b'a' + rng.below(26) as u8) as char).to_string()),
        _ => json!({
            "spaces and \"quotes\"": rng.below(100),
            "line\nbreak": "tab\there",
            "unicode": "caf\u{e9} \u{1f600}",
        }),
    }
}

fn value(rng: &mut Rng, depth: usize) -> Value {
    if depth == 0 {
        return scalar(rng);
    }
    match rng.below(4) {
        0 => {
            let mut map = Map::new();
            for i in 0..rng.below(5) {
                map.insert(format!("k{i}"), value(rng, depth - 1));
            }
            Value::Object(map)
        }
        1 => Value::Array((0..rng.below(5)).map(|_| value(rng, depth - 1)).collect()),
        _ => scalar(rng),
    }
}

fn is_identity(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Rebuild an object with its keys inserted in the opposite order. The default
/// `serde_json::Map` sorts keys, so the two must be the same document; enabling
/// `preserve_order` would make this property fail, which is the point.
fn reversed(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map.iter().rev() {
                out.insert(k.clone(), reversed(v));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(reversed).collect()),
        other => other.clone(),
    }
}

#[test]
fn argument_identity_is_a_stable_canonical_hash() {
    assert!(
        is_identity(&args_identity(&json!({}))),
        "the empty argument object has a lowercase hex identity"
    );

    let mut rng = Rng::new(0x00de_ad41_1de9_071f);
    for _ in 0..2_000 {
        let v = value(&mut rng, 3);
        let once = args_identity(&v);
        assert!(is_identity(&once), "not a sha256 hex identity: {once}");
        assert_eq!(once, args_identity(&v), "the same value hashes twice: {v}");
        assert_eq!(
            once,
            args_identity(&reversed(&v)),
            "key order changed the identity: {v}"
        );
    }
}

#[test]
fn different_arguments_do_not_share_an_identity() {
    let corpus: Vec<Value> = vec![
        json!({}),
        json!([]),
        json!(null),
        json!({ "path": "src/main.rs" }),
        json!({ "path": "src/main.rs", "line": 1 }),
        json!({ "path": "src/main.rs", "line": "1" }),
        json!({ "path": "src/main.rs", "line": 10 }),
        json!({ "path": "src/main.rs ", "line": 1 }),
        json!({ "a": { "b": [1, 2, 3] } }),
        json!({ "a": { "b": [1, 2] } }),
        json!([1, 2, 3]),
        json!([1, 2, 30]),
        json!({ "x": true }),
        json!({ "x": false }),
    ];
    for (i, left) in corpus.iter().enumerate() {
        for right in &corpus[i + 1..] {
            if left == right {
                continue;
            }
            assert_ne!(
                args_identity(left),
                args_identity(right),
                "two different calls share an identity: {left} and {right}"
            );
        }
    }

    // Generated pairs: two structurally different objects must stay apart.
    let mut rng = Rng::new(0x5eed_1de9);
    for _ in 0..1_000 {
        let a = value(&mut rng, 2);
        let b = value(&mut rng, 2);
        if a != b {
            assert_ne!(
                args_identity(&a),
                args_identity(&b),
                "two generated calls share an identity: {a} and {b}"
            );
        }
    }
}

/// A small text made of the lines a merge sees: blank, indented, non-ASCII, a
/// line with no trailing newline, and a final newline or no final newline.
fn lines_text(rng: &mut Rng) -> String {
    const LINES: &[&str] = &["", "alpha", "beta", "  indented", "café", "x = 1", "}"];
    let count = rng.below(9);
    let mut out = String::new();
    for i in 0..count {
        out.push_str(LINES[rng.below(LINES.len())]);
        if i + 1 < count || rng.below(2) == 0 {
            out.push('\n');
        }
    }
    out
}

#[test]
fn a_merge_passes_an_untouched_side_through_unchanged() {
    let mut rng = Rng::new(0x3ee_5eed);
    for _ in 0..1_500 {
        let base = lines_text(&mut rng);
        let ours = lines_text(&mut rng);
        let theirs = lines_text(&mut rng);

        // One side untouched: the other side is the answer, byte for byte.
        let clean = |m: Merged| match m {
            Merged::Clean(text) => text,
            Merged::Conflicts(regions) => panic!("unexpected conflict: {regions:?}"),
        };
        assert_eq!(
            clean(merge(&base, &base, &theirs, Inserts::Conflict).unwrap()),
            theirs,
            "an untouched ours side changed theirs"
        );
        assert_eq!(
            clean(merge(&base, &ours, &base, Inserts::Conflict).unwrap()),
            ours,
            "an untouched theirs side changed ours"
        );
        // Both sides made the same change: it is made once, not twice.
        assert_eq!(
            clean(merge(&base, &ours, &ours, Inserts::Conflict).unwrap()),
            ours,
            "the same change on both sides was not made once"
        );

        // Whatever the inputs, the merge answers, and every conflict names a
        // non-empty region of the base text.
        if let Merged::Conflicts(regions) =
            merge(&base, &ours, &theirs, Inserts::Conflict).unwrap()
        {
            let base_lines = base.split_inclusive('\n').count();
            for region in regions {
                // A conflict is a range of base lines, or the point between two
                // lines when both sides inserted something there.
                assert!(region.start <= region.end, "{region:?} runs backwards");
                assert!(
                    region.end <= base_lines,
                    "{region:?} is outside {base_lines} base lines"
                );
                assert!(
                    !region.ours.is_empty() || !region.theirs.is_empty(),
                    "{region:?} conflicts over no change"
                );
            }
        }
    }
}
