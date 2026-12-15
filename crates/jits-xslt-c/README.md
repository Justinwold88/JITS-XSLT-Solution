# `jits-xslt-c` (C API — `libxslt`-Style Subset)

Memory-safe, zero-C-core **XSLT 1.0** C ABI (`cdylib` + `staticlib`) backed by `jits-xslt-core`, providing a `libxslt`-familiar lifecycle (`jits_xslt_parse_stylesheet`, `jits_xslt_apply_stylesheet`, `jits_xslt_free_stylesheet`) with secure defaults and panic-safe FFI boundaries.

## Build & Run C Test Harness

```bash
cargo build --release --manifest-path crates/jits-xslt-c/Cargo.toml
cc -std=c11 -Wall -Wextra -Werror   -I crates/jits-xslt-c/include   crates/jits-xslt-c/tests/test_c_api.c   crates/jits-xslt-c/target/release/libjits_xslt_c.a   -lpthread -ldl -lm   -o /tmp/test_c_api
/tmp/test_c_api
```

## Header

See [`include/jits_xslt.h`](include/jits_xslt.h) for the full C99/C11 API, status codes, and memory ownership rules.
