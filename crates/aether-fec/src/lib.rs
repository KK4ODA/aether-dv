//! `aether-fec`: an error-correcting envelope for Aether DV frames on
//! D-STAR slow data, which itself has no error correction (docs/03 §1.1).
//!
//! Pure library: no I/O, no clocks, no threads. Design and measurements:
//! `docs/adr/0010-error-correcting-link.md`. Validation level: **Simulated**.
//!
//! * [`gf`]: GF(256) arithmetic
//! * [`rs`]: Reed-Solomon inside each packet (errors and erasures)
//! * [`erasure`]: parity packets across packets (rebuilds lost ones)
//! * [`codec`]: the packet layout, encoder and streaming decoder
//! * [`sim`]: a model of a DV slow data link with bit errors

pub mod codec;
pub mod crc32;
pub mod erasure;
pub mod gf;
pub mod rs;
pub mod sim;

pub use codec::{encode, encode_packets, group, max_frame, Decoder, Params, Stats};
