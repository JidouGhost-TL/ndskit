//! The demo movies shipped with the official middleware, checked against their documented
//! encoding settings (never committed).
//!
//! `NDS_MEDIA_SDK_DEMOS=<dir>` with `mods/` (libMobiclip 1.2.2 `build/demos/Mobiclip/data`)
//! and `vx/` (libVX 1.5.0.0 `build/demos/libVX/data`). The Mobiclip settings are the
//! "Video resources compression settings" annex of `QuickStart.pdf`; the VX ones come from
//! the source AVIs that ship next to each `.vx` (frame count, rate, audio format).

use nds_media::{Mods, Vx};
use std::path::PathBuf;

#[test]
fn sdk_demo_movies() {
    let Ok(dir) = std::env::var("NDS_MEDIA_SDK_DEMOS") else {
        eprintln!("NDS_MEDIA_SDK_DEMOS not set; skipping");
        return;
    };
    let dir = PathBuf::from(dir);
    // (file, fps, audio codec, tracks, rate) per QuickStart 1.2.2.
    let mods = [
        ("DS_up.mods", 12.5, 2, 1, 16000),
        ("DS_down.mods", 12.5, 0, 0, 0),
        ("DS_stereo.mods", 25.0, 2, 2, 16000),
        ("DS_mono.mods", 25.0, 2, 1, 16000),
        ("DS_effectiveUsage.mods", 25.0, 2, 1, 16000),
        ("DS_Multitrack.mods", 25.0, 3, 4, 16000),
    ];
    for (f, fps, codec, tracks, rate) in mods {
        let d = std::fs::read(dir.join("mods").join(f)).unwrap();
        let m = Mods::parse(&d).unwrap();
        assert_eq!((m.width, m.height), (256, 192), "{f}");
        assert_eq!(m.fps(), fps, "{f}");
        assert_eq!(
            (m.audio_codec, m.audio_tracks, m.audio_rate),
            (codec, tracks, rate),
            "{f}"
        );
        if codec != 0 {
            assert_eq!(m.inferred_samples_per_packet(), Some(256), "{f}");
        }
        assert_eq!(m.to_bytes(), d);
    }
    // DS_Multitrack: "Keyframe Maximum interval to 1 second" at 25 fps.
    let m = Mods::parse(&std::fs::read(dir.join("mods/DS_Multitrack.mods")).unwrap()).unwrap();
    assert!(m.keyframes.windows(2).all(|w| w[1].0 - w[0].0 <= 25));

    // (file, frames, fps, rate, tracks) from the source AVIs.
    let vx = [
        ("scr1_audio_mono.vx", 600, 30.0, 16384, 1),
        ("scr1_audio_stereo.vx", 600, 30.0, 16384, 2),
        ("scrU_audio_mono.vx", 299, 15.0, 16384, 1),
        ("scrD.vx", 299, 15.0, 0, 0),
    ];
    for (f, frames, fps, rate, tracks) in vx {
        let d = std::fs::read(dir.join("vx").join(f)).unwrap();
        let v = Vx::parse(&d).unwrap();
        assert_eq!(
            (v.frame_count, v.fps(), v.audio_rate, v.audio_tracks),
            (frames, fps, rate, tracks),
            "{f}"
        );
        if tracks != 0 {
            let audio = v.audio_packets() as f64 * 128.0 / rate as f64;
            assert!(
                (audio - v.duration_secs()).abs() < 2.0 / fps,
                "{f}: audio {audio}"
            );
        }
        assert_eq!(v.to_bytes(), d);
    }
}
