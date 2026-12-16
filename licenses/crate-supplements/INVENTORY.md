# Cargo license supplements

These exact crate versions declare a license but have no standalone license file matched by the packaging rule. This inventory covers the resolved lockfile, not only libraries linked into a particular binary. The license column gives the option used for these notices. Other options remain available under the upstream terms.

Each source revision is taken from the crate’s .cargo_vcs_info.json. Cargo references are inclusive line numbers from the unmodified package in cargo-registry/<crate-version>/ in the corresponding source distribution. Original source headers and all other license options remain there. Upstream files are copied verbatim from the pinned revision. SHA-256 values identify the original bytes, with LF line endings.

For both Zune crates the package metadata and source headers offer MIT, Apache-2.0 or Zlib. The repository's LICENSE.md lists only MIT and Apache-2.0. These notices use Apache-2.0, an option common to both. The upstream LICENSE-ZLIB is preserved as an alternative, not a separate condition. The Apache license text comes directly from the Apache Software Foundation. Revision identifies the crate source.

| Supplemental file | License | Source | Revision | SHA-256 |
| --- | --- | --- | --- | --- |
| asn1-rs-impl-0.2.0/LICENSE-MIT | MIT | [upstream](https://raw.githubusercontent.com/rusticata/asn1-rs/a20e5f7319c896737ad0f2557037817b91ad854f/LICENSE-MIT) | a20e5f7319c896737ad0f2557037817b91ad854f | a5c61b93b6ee1d104af9920cf020ff3c7efe818e31fe562c72261847a728f513 |
| qrcodegen-1.8.0/LICENSE-MIT | MIT | Cargo src/lib.rs:1-22 | 720f62bddb7226106071d4728c292cb1df519ceb | 29dd69709492b2f774fc322f0c18835d26a481fb02cd225beff64e32675d5e76 |
| r-efi-6.0.0/COPYRIGHT | MIT | Cargo AUTHORS:53-56 | 7e1b0322d31d625f81a5656096330934f9cd835d | 0d7a797d3fec03011f5e0a7505af0dab2b5d3959f02ed1cf8071b28f1258722d |
| r-efi-6.0.0/LICENSE-MIT | MIT | Cargo AUTHORS:1-24 | 7e1b0322d31d625f81a5656096330934f9cd835d | 82bb9b1f4861e1ca6d828b458ceaecaf7fcd77255b73c23667a1e73befa161f1 |
| rsqlite-vfs-0.2.0/LICENSE-MIT | MIT | [upstream](https://raw.githubusercontent.com/Spxg/sqlite-wasm-rs/3d8318430bacd7d6a1aafdf5b5e54fb0fee8d451/LICENSE) | 3d8318430bacd7d6a1aafdf5b5e54fb0fee8d451 | e1c1975c3474cce31722836f101a40ffaf1cc784e4d2f38ce3e77b9712934e78 |
| symphonia-codec-aac-0.5.5/LICENSE-MPL-2.0 | MPL-2.0 | [upstream](https://raw.githubusercontent.com/pdeljanov/Symphonia/6d533f26150953a882a6a111ebd13f0abf7129d5/LICENSE) | 6d533f26150953a882a6a111ebd13f0abf7129d5 | c76f740d1521b9bed9ca7a04ad526c310493c62621b1341d623b431736533b30 |
| symphonia-codec-aac-0.5.5/NOTICE-2019-2022 | MPL-2.0 | Cargo src/aac/codebooks.rs:1-6 | 6d533f26150953a882a6a111ebd13f0abf7129d5 | 56e5159fec231592f9013cda37e432ebac2276e63a5af4d26d99cd43b0507d76 |
| symphonia-core-0.5.5/LICENSE-MPL-2.0 | MPL-2.0 | [upstream](https://raw.githubusercontent.com/pdeljanov/Symphonia/6d533f26150953a882a6a111ebd13f0abf7129d5/LICENSE) | 6d533f26150953a882a6a111ebd13f0abf7129d5 | c76f740d1521b9bed9ca7a04ad526c310493c62621b1341d623b431736533b30 |
| symphonia-core-0.5.5/NOTICE-2019-2022 | MPL-2.0 | Cargo src/audio.rs:1-6 | 6d533f26150953a882a6a111ebd13f0abf7129d5 | 56e5159fec231592f9013cda37e432ebac2276e63a5af4d26d99cd43b0507d76 |
| symphonia-core-0.5.5/NOTICE-2019-2023 | MPL-2.0 | Cargo src/dsp/mdct/no_simd.rs:1-6 | 6d533f26150953a882a6a111ebd13f0abf7129d5 | 4f87c6382dadb42e2fa53157dfa31e2bfbfbd2be3e94e34def059af0c691b026 |
| zune-core-0.4.12/LICENSE-APACHE | Apache-2.0 | [Apache Software Foundation](https://www.apache.org/licenses/LICENSE-2.0.txt) | f8fbb123d5ed04441e8324a555bfcda0cb1bd28f | cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30 |
| zune-core-0.4.12/LICENSE-ZLIB | Apache-2.0 | [upstream](https://raw.githubusercontent.com/etemesi254/zune-image/f8fbb123d5ed04441e8324a555bfcda0cb1bd28f/LICENSE-ZLIB) | f8fbb123d5ed04441e8324a555bfcda0cb1bd28f | 7fa429541e55b1509909e058f2d21a37467e4958ec713b357f6e0cf9dc4ee352 |
| zune-core-0.4.12/LICENSE.md | Apache-2.0 | [upstream](https://raw.githubusercontent.com/etemesi254/zune-image/f8fbb123d5ed04441e8324a555bfcda0cb1bd28f/LICENSE.md) | f8fbb123d5ed04441e8324a555bfcda0cb1bd28f | c6dff146a9f31848ac296faa5a08a4253caf2c384c86f906dc99e7fc0a39cc8c |
| zune-jpeg-0.4.21/LICENSE-APACHE | Apache-2.0 | [Apache Software Foundation](https://www.apache.org/licenses/LICENSE-2.0.txt) | fa2c767a01d7d9373911d0bf63e0588553d67e0e | cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30 |
| zune-jpeg-0.4.21/LICENSE-ZLIB | Apache-2.0 | [upstream](https://raw.githubusercontent.com/etemesi254/zune-image/fa2c767a01d7d9373911d0bf63e0588553d67e0e/LICENSE-ZLIB) | fa2c767a01d7d9373911d0bf63e0588553d67e0e | 7fa429541e55b1509909e058f2d21a37467e4958ec713b357f6e0cf9dc4ee352 |
| zune-jpeg-0.4.21/LICENSE.md | Apache-2.0 | [upstream](https://raw.githubusercontent.com/etemesi254/zune-image/fa2c767a01d7d9373911d0bf63e0588553d67e0e/LICENSE.md) | fa2c767a01d7d9373911d0bf63e0588553d67e0e | c6dff146a9f31848ac296faa5a08a4253caf2c384c86f906dc99e7fc0a39cc8c |
