---
title: Learning Rust
aliases: [rust-learning, rust notes]
tags: [learning, rust, programming]
created: 2024-11-01
---

# Learning Rust

## Key Concepts

### Ownership & Borrowing
Every value has exactly one owner. When the owner goes out of scope, the value is dropped. Borrowing lets you reference without owning.

### Pattern Matching
```rust
match value {
    Some(x) if x > 10 => println!("big: {x}"),
    Some(x) => println!("small: {x}"),
    None => println!("nothing"),
}
```

### Error Handling
Prefer `Result<T, E>` over panics. Use `?` operator for propagation. `anyhow` for applications, `thiserror` for libraries.

## Resources

- [The Rust Book](https://doc.rust-lang.org/book/)
- [Rust by Example](https://doc.rust-lang.org/rust-by-example/)
- [[projects/Rust Vault]] — hands-on practice

## Study Log

| Date | Topic | Notes |
|------|-------|-------|
| 2024-11-01 | Ownership | Finally clicked after ch4 |
| 2024-11-15 | Traits | Like interfaces but better |
| 2024-12-01 | Async | tokio vs async-std |
| 2024-12-10 | Started [[projects/Rust Vault|rust-vault]] | Real project practice |

#study-notes
