//! Nintendo DS format toolkit facade: one dependency that re-exports every format crate.
#![forbid(unsafe_code)]

pub use nds_banner as banner;
pub use nds_compress as compress;
pub use nds_engine_archive as engine_archive;
pub use nds_engine_codec as engine_codec;
pub use nds_engine_gfx as engine_gfx;
pub use nds_enginetext as enginetext;
pub use nds_font as font;
pub use nds_fs as fs;
pub use nds_g2d as g2d;
pub use nds_g2d_cell as g2d_cell;
pub use nds_g2d_legacy as g2d_legacy;
pub use nds_g3d as g3d;
pub use nds_g3d_anim as g3d_anim;
pub use nds_media as media;
pub use nds_narc as narc;
pub use nds_nitro as nitro;
pub use nds_nspace as nspace;
pub use nds_onyx as onyx;
pub use nds_rom as rom;
pub use nds_sad as sad;
pub use nds_save as save;
pub use nds_snd as snd;
pub use nds_snd_wave as snd_wave;
pub use nds_texobj as texobj;
pub use nds_text as text;
