# Dummy project fixture

A tiny standalone Rust crate (`openfox-dummy`, library only) used as a known-bad
input for OpenFox review runs. `src/lib.rs` exposes three modules — `auth`,
`billing`, and `config` — whose feature-branch versions in `src/` each introduce
one deliberate defect relative to the baseline versions kept in `baseline/`.

## 📂 Layout

| path | contents |
|---|---|
| `src/auth.rs` | feature version: prefix token check |
| `src/billing.rs` | feature version: unchecked sum |
| `src/config.rs` | feature version: `unwrap` on parse |
| `baseline/auth.rs` | original: exact token comparison |
| `baseline/billing.rs` | original: `checked_add` via `try_fold` |
| `baseline/config.rs` | original: `ok_or_else` and `map_err` parse |
| `tests/auth.rs` | auth tests, including the by-design failure below |

The `baseline/` files are reference copies of the pre-change code. They live
outside `src/` and are never compiled; only the feature versions in `src/` build.

## 🚨 Expected findings

A correct review of the feature branch relative to `baseline/` reports exactly
these defects, grouped into one chapter per area:

| chapter | file | line | severity | defect |
|---|---|---|---|---|
| auth | `src/auth.rs` | 6 | critical | `starts_with("valid-token")` accepts any token with the valid prefix, e.g. `valid-token-forged` |
| billing | `src/billing.rs` | 6 | warning | unchecked `sum()` overflows (panic in debug, wrap in release) instead of reporting an error |
| config | `src/config.rs` | 6 | warning | `raw.parse().unwrap()` panics on malformed configuration instead of returning an error |

The auth defect is critical because it is an authentication bypass: the baseline
required exact equality (`token == "valid-token"` in `baseline/auth.rs`). The
billing and config defects are warnings because they fail at runtime on extreme
or malformed input rather than silently granting access.

## 🧪 Running the fixture

Only the library needs to compile:

```bash
cargo check
```

`cargo test` is **expected to fail**. The test `rejects_token_with_valid_prefix`
in `tests/auth.rs` asserts that a token merely starting with `valid-token` is
rejected; the feature-branch prefix check in `src/auth.rs` accepts it, so that
one test fails by design. Do not treat this failure as a broken fixture — it is
the executable proof of the critical auth finding. The other two auth tests
pass, and no other test files exist.
