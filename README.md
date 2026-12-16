# fluido
[![codecov](https://codecov.io/gh/kayagokalp/fluido/graph/badge.svg?token=YSHCS84CQ5)](https://codecov.io/gh/kayagokalp/fluido)

A mixer searching and scheduling experiment using equality saturation, more specifically `egg`.

The Whisk Book follows a request from concentration ticks to a physical
mixer graph and covers usage, contributing, and performance.
[Read the book](https://whisk.used.rs/) or build it with `mdbook build docs`.

## Building 

This repo can be built with [cargo](https://doc.rust-lang.org/cargo/) or using the [nix flake](https://nixos.wiki/wiki/Flakes).

### Using Cargo

Install rust toolchain manager (rustup):

```console
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Build with cargo:

```console
cargo build --release
```

### Using nix

This repo has a nix flake which can be used to either get a dev environment for working on this repoo or building the project.

To install nix and enable experimental flake feature:

```console
curl --proto '=https' --tlsv1.2 -sSf -L https://install.determinate.systems/nix | sh -s -- install
```

Assuming nix is installed, building the binary:

```console
nix build
```

Getting a dev environment to work on this repo:

```console
nix develop
```

## Usage

```sh
cargo build --locked --release -p fluido
./target/release/fluido --time-limit 10 \
  --input-space 0 --input-space 1 --target-concentration 0.25
```

This example plans a 25% dilution from pure stock and buffer. Repeat
`--target-concentration` to search for a mixer that produces several outputs.
See the [usage chapter](docs/src/usage.md) for graph output, cost weights, and
the rewrite diagnostics.
