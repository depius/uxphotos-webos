# Veloce Matroska 0.1.7

The published crate archive records upstream revision `5c7020d62a869ace14af43aa5bfe9c49499c6bea`. This copy includes the library and upstream tests under the crate's MIT license option.

UxPhotos limits metadata reads to 12 MiB, indexed samples to 180,000 across all tracks and each scanned cluster to 16,384 block headers. The application adds a read and time budget at the byte-source boundary. It uses only bounded indexing and reads selected frame payloads through its existing range reader.

[Published crate source](https://docs.rs/crate/veloce-matroska/0.1.7/source/) · [Declared upstream repository](https://github.com/magosam/veloce)
