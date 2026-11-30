# Vorma Renderer Examples

This directory contains minimal React, Preact, and Solid applications that share
one Rust HTTP server in [`./server/`](./server/). Each renderer directory is a
standalone Node package so that each example installs only its own renderer peer
dependencies.

## Install dependencies

Install dependencies inside the renderer directory that you want to run
(`react/`, `preact/`, or `solid/`):

```sh
cd react
pnpm install
```

## Run in development

Run `vorma dev` from the chosen renderer directory:

```sh
cd react
pnpm run dev
```

After you install dependencies in a renderer directory, you can also run
`pnpm run dev:react`, `pnpm run dev:preact`, or `pnpm run dev:solid` from
`examples/vorma/`.

## Build and serve a production bundle

Build the client bundle from the chosen renderer directory, and then start the
shared Rust server from that same directory so that it serves `./dist`:

```sh
cd react
pnpm exec vorma build vorma.config.ts
PORT=8080 cargo run --manifest-path ../server/Cargo.toml
```
