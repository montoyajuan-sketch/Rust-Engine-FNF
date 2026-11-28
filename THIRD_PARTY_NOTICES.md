# Third-party notices

## AniCraft timeline evaluation

Rust Engine FNF's FlxAnimate timeline reader adapts the nested-timeline evaluation model from
[AniCraft](https://github.com/storytold/anicraft), specifically its Graphic-vs-MovieClip frame
selection and continuous MovieClip playhead logic from
[`crates/doc/src/eval.rs`](https://github.com/storytold/anicraft/blob/main/crates/doc/src/eval.rs).

The FlxAnimate JSON parser, spritemap handling, atlas drawing, and Rust Engine integration are
Rust Engine FNF code. AniCraft's project is dual-licensed under MIT OR Apache-2.0. The original
license texts and upstream NOTICE are preserved in `third_party/anicraft/`.

Copyright (c) 2026 ArtCraft Team and the AniCraft contributors.

## Psych Online character-select reference assets

The character-select reference assets under `assets/images/charSelect`, `assets/images/randomChill.png`, selected sound effects, and `assets/music/stayFunky.ogg` are adapted from [Funkin-Psych-Online](https://github.com/Snirozu/Funkin-Psych-Online). The upstream project provides these materials under Apache License 2.0. The upstream license and a file-level description are preserved in `third_party/psych-online/`.

Rust Engine FNF's Character Select implementation is a separate Rust adaptation. It uses the engine's character renderer, Macroquad drawing, asset resolver, input mapping, and layout editor.

## Vendored Rust dependencies

`vendor/macroquad/` contains the locally patched Macroquad 0.4.16 source, declared by its Cargo manifest as MIT OR Apache-2.0; both upstream license texts are preserved in that folder. `vendor/quad-snd/` contains the locally patched quad-snd 0.2.8 source; its Cargo manifest declares MIT/Apache-2.0. The vendored source trees retain their upstream metadata and notices.