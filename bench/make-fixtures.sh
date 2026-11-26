#!/usr/bin/env bash
# Creates files that exercise save fidelity and a large file for the scroll benchmark.
# Usage: bench/make-fixtures.sh <output-directory>
set -euo pipefail
out="${1:?usage: make-fixtures.sh <output-directory>}"
mkdir -p "$out"
printf 'line one\r\nline two\r\nline three\r\n' >"$out/crlf.txt"
printf 'no trailing newline' >"$out/no_newline.txt"
printf 'def f():\n\treturn 1\n\t\tx\n' >"$out/tabs.txt"
printf '\xef\xbb\xbfbom first\nsecond\n' >"$out/bom.txt"
printf '中文 emoji 🦀 e\xcc\x81\n\n\n' >"$out/unicode.txt"
printf 'mixed\r\nendings\nhere\r' >"$out/mixed.txt"
printf '\xff\xfeh\x00i\x00\r\x00\n\x00\x3d\xd8\x80\xdc!\x00' >"$out/utf16le.txt"
printf '\xfe\xff\x00h\x00i\x00\r\x00\n\xd8\x3d\xdc\x80\x00!' >"$out/utf16be.txt"
printf 'ab\xff\xfecd\n' >"$out/invalid_utf8.txt"
printf '' >"$out/empty.txt"
cat >"$out/sample.rs" <<'RUST'
use std::collections::HashMap;

/// A tiny sample used to check syntax highlighting.
fn main() {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for word in "the quick brown fox jumps over the lazy dog".split(' ') {
        *counts.entry(word).or_insert(0) += 1;
    }
    println!("{counts:?} // done");
}
RUST
for _ in $(seq 1 4000); do cat "$out/sample.rs"; done >"$out/big.rs"
