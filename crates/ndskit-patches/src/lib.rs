//! Clean-room verified IPS patch registry for `ndskit-patches`.
//!
//! Generated automatically from a verified patch manifest.
//! This crate is `#![no_std]`, forbids unsafe code, and has zero runtime dependencies.

#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

/// Metadata and embedded IPS payload for a verified binary patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatchEntry {
    /// Unique deterministic patch identifier.
    pub id: &'static str,
    /// Human-readable patch title.
    pub title: &'static str,
    /// Short description of what this patch modifies.
    pub description: &'static str,
    /// Optional patch category label.
    pub category: &'static str,
    /// Lowercase hex SHA-256 digest of the expected base binary (empty if unspecified).
    pub base_sha256: &'static str,
    /// Lowercase hex SHA-256 digest of the embedded IPS payload.
    pub ips_sha256: &'static str,
    /// Lowercase hex SHA-256 digest of the expected patched binary (empty if unspecified).
    pub target_sha256: &'static str,
    /// Optional descriptive tags.
    pub tags: &'static [&'static str],
    /// Raw IPS patch bytes starting with `PATCH` and ending with `EOF`.
    pub ips_bytes: &'static [u8],
}

/// All embedded patches, sorted deterministically by `id`.
pub const PATCHES: &[PatchEntry] = &[
    PatchEntry {
        id: "A59E-r0-ae323605-dm0",
        title: "Debug menu enablement (A59E-r0-ae323605-dm0)",
        description: "Makes a debug menu that retail code never requests reachable: mov r0, #0x14 -> mov r0, #0x18. 1 byte(s) at ROM offset(s) 0x4f1c. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "ae323605c8918a5a4e0aba24ececd6ad0e34442f5485a76a302d070d471bcbf3",
        ips_sha256: "e4b9f2222c628ddf3826a5471395388decb920aa5b58240a73ea527cd4f38905",
        target_sha256: "a1fb2de78a5e65fdc4a941e4af02c02f5b1cec74a7ea1912777dbf50dab384db",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-divergence-only"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0x4F, 0x1C, 0x00, 0x01, 0x18, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "ABME-r0-9450822c-dm1",
        title: "Debug menu enablement (ABME-r0-9450822c-dm1)",
        description: "Makes a debug menu that retail code never requests reachable: movne r1, #0xf -> movne r1, #0x6. 1 byte(s) at ROM offset(s) 0xcb2b. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "9450822c3dc34ed44b8b365d9e1f616b96c39d3f1eb17e25b52093927bc566f4",
        ips_sha256: "3475d956d8bfd017dca0f05ee4601c0c1cc0e5394e60a3ea889bc2e685ba7ea6",
        target_sha256: "9bd04062ddafd3866c0d5b058a0b39ff7fbc4a922ac11edd15f44c089c08f009",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-divergence-only"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0xCB, 0x2B, 0x00, 0x01, 0x06, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "ABMP-r0-e4dbab34-dm1",
        title: "Debug menu enablement (ABMP-r0-e4dbab34-dm1)",
        description: "Makes a debug menu that retail code never requests reachable: movne r1, #0xf -> movne r1, #0x6. 1 byte(s) at ROM offset(s) 0xcbf4. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "e4dbab34fdaedbcfc17e10e6482528fb69ad79d1e12660860e7690d5bc60ef44",
        ips_sha256: "f9ddd15481e26c8ed23ae836b1c90b29ced0731586e6932fb563cbca8459e6f6",
        target_sha256: "69bb3654532f6d3cb539d3da3fd1f7689370d22cbda23e4c5405ca2336ede8db",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-divergence-only"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0xCB, 0xF4, 0x00, 0x01, 0x06, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "ACHP-r0-72fe824d-dm3",
        title: "Debug menu enablement (ACHP-r0-72fe824d-dm3)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 3 byte(s) at ROM offset(s) 0x5bfc. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "72fe824d5fba107bce221eb85eee4da54295a9b1dfc47f5176ed7752a6f5006d",
        ips_sha256: "8b65eaed14f39b863280f57b024ec8fb24213ed30c2fd415dfdf30d5c3b5c95e",
        target_sha256: "b8c2b5800a2fea9ec732279e5cdec07d7fb97a6740b31328283bb28c1825ea3c",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0x5B, 0xFC, 0x00, 0x03, 0x55, 0xFE, 0xFF, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "AIPE-r0-e92380cc-dm1",
        title: "Debug menu enablement (AIPE-r0-e92380cc-dm1)",
        description: "Makes a debug menu that retail code never requests reachable: mov r3, #0x2e -> mov r3, #0x2. 1 byte(s) at ROM offset(s) 0x50770. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "e92380cc3cc13d8f65929e22545916d92521b04d5c8ed22db39d8320ca07d196",
        ips_sha256: "0c5dac44aaac997ae2cc9508d8df5848d0b786494b780cab52565edb7fcd5e39",
        target_sha256: "cbddad84e66bc85387e552d04a52249d7e6d2c20b10fec829618c2c03267c352",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-divergence-only"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x05, 0x07, 0x70, 0x00, 0x01, 0x02, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "ALRJ-r0-9e001c0e-dm0",
        title: "Debug menu enablement (ALRJ-r0-9e001c0e-dm0)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 4 byte(s) at ROM offset(s) 0x4bc0. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "9e001c0e2ad9efe683a67e9b4abc35168f2604cb82eef119f951e5ba01f32a12",
        ips_sha256: "40bbb61e43191529fc948c2f5ccdef6c3ab773beda39c26623af02805f5b2cde",
        target_sha256: "ee5585d55b7b149bdd609919038c9afc1a29509e46fd9fc9f61e16c6d69d8438",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0x4B, 0xC0, 0x00, 0x04, 0x00, 0x00, 0xA0, 0xE1, 0x45, 0x4F,
            0x46,
        ],
    },
    PatchEntry {
        id: "AMNJ-r0-8eb36fb6-dm0",
        title: "Debug menu enablement (AMNJ-r0-8eb36fb6-dm0)",
        description: "Makes a debug menu that retail code never requests reachable: mov r1, #6 -> mov r1, #0x0. 1 byte(s) at ROM offset(s) 0x4b90. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "8eb36fb691b52f957de23480468c9a62042ba5121a63faccc97338e2c6c8c2e4",
        ips_sha256: "f8fe033ad8e45e54c83c51bfce5f4fd4d26b87d955de805303cd45b772ad3682",
        target_sha256: "6f35799622dc861424bad164813baa9d0f0860047f5d9d12d55167483a0073f0",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-divergence-only"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0x4B, 0x90, 0x00, 0x01, 0x00, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "AMNJ-r1-ab90c05e-dm0",
        title: "Debug menu enablement (AMNJ-r1-ab90c05e-dm0)",
        description: "Makes a debug menu that retail code never requests reachable: mov r1, #6 -> mov r1, #0x0. 1 byte(s) at ROM offset(s) 0x4b90. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "ab90c05e9a857a5ea0b6218f74250a979900b9d3a5a23d5153dfa2442dfe1acc",
        ips_sha256: "f8fe033ad8e45e54c83c51bfce5f4fd4d26b87d955de805303cd45b772ad3682",
        target_sha256: "164f865e56891f8c88f57df689c6dd2db362c3171368fc495f478a18c3d1dc8a",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0x4B, 0x90, 0x00, 0x01, 0x00, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "AR4J-r0-0628b6d6-dm0",
        title: "Debug menu enablement (AR4J-r0-0628b6d6-dm0)",
        description: "Makes a debug menu that retail code never requests reachable: mov r1, #1 -> mov r1, #0x0. 1 byte(s) at ROM offset(s) 0x4b94. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "0628b6d65bee52569931ab852b6eb13e8b06673ce51b70e4771ead0e9aa6e940",
        ips_sha256: "c3a2094c1f17de5cf8eb5dbae17f0cc545fbe514789c4cf1229bb008f90edc3d",
        target_sha256: "51560366b9a4095dd5eb701fda302b73c2cdd6c4ffddda01e3a29cebf3e971dd",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0x4B, 0x94, 0x00, 0x01, 0x00, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "AR4J-r1-782436f1-dm0",
        title: "Debug menu enablement (AR4J-r1-782436f1-dm0)",
        description: "Makes a debug menu that retail code never requests reachable: mov r1, #1 -> mov r1, #0x0. 1 byte(s) at ROM offset(s) 0x4b94. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "782436f1ef736f6f715506a06ae50da1a7c51d1f5a8e0d1dec4bd41535ff9695",
        ips_sha256: "c3a2094c1f17de5cf8eb5dbae17f0cc545fbe514789c4cf1229bb008f90edc3d",
        target_sha256: "d14152dcf6ee06198869c2110536e190525367c65e9dcf9355092a568f8fdf45",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-divergence-only"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0x4B, 0x94, 0x00, 0x01, 0x00, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "BRZJ-r0-4f93b189-dm0",
        title: "Debug menu enablement (BRZJ-r0-4f93b189-dm0)",
        description: "Makes a debug menu that retail code never requests reachable: mov r0, #0x220 -> mov r0, #0x1. 2 byte(s) at ROM offset(s) 0x5348, 0x5349. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "4f93b18955d6ac66288c3221973e2eeac9c8500f3c46956356eb2ef4aa407f0d",
        ips_sha256: "9f0ad41dc54a1287b55bacd8f4aaef8648f3782e82fe2fae8bdc26186b632636",
        target_sha256: "b0da0a570d7b2fce129c980012f9b823782533988bf674bc4fe067b22954ca77",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0x53, 0x48, 0x00, 0x02, 0x01, 0x00, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "BYTE-r0-2fa7c6d9-dm0",
        title: "Debug menu enablement (BYTE-r0-2fa7c6d9-dm0)",
        description: "Makes a debug menu that retail code never requests reachable: movs r1, #0 -> mov r1, #0x1. 1 byte(s) at ROM offset(s) 0x60c6a. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "2fa7c6d9bb1b20e9b950b8aca04598529fd7eb23965830109ae392c27fc0bd6d",
        ips_sha256: "8150e3b1e6e6a634319dfc92b070bf44bc04da09892f11769ef73b5afa732159",
        target_sha256: "2c2c513aa264ee82a08ed9e99555ca9254e475d809567735ea754b4adbe363d9",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x06, 0x0C, 0x6A, 0x00, 0x01, 0x01, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "CCYE-r0-ea7bd7eb-dm0",
        title: "Debug menu enablement (CCYE-r0-ea7bd7eb-dm0)",
        description: "Forces the guard of a debug menu that retail never enables: ldr r0, [r0, #0x14] -> mov r0, #0x1. 3 byte(s) at ROM offset(s) 0x2d478. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "ea7bd7ebdf932edda2ee2ae1f6ee1ec99f40e2f948f2725af4b2be53dd6813c7",
        ips_sha256: "9d10c5f4ea11bd5c0d0ba9058a6a5cc70de96e15d2106d05284e91dcac7a4055",
        target_sha256: "4a4d2c09bbb5ec107785c57e89dffc51debab9402b3b0cb7aed8f08b4d8bb4f2",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x02, 0xD4, 0x78, 0x00, 0x01, 0x01, 0x02, 0xD4, 0x7A, 0x00, 0x02,
            0xA0, 0xE3, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "CCYP-r0-fe7011ed-dm0",
        title: "Debug menu enablement (CCYP-r0-fe7011ed-dm0)",
        description: "Forces the guard of a debug menu that retail never enables: ldr r0, [r0, #0x14] -> mov r0, #0x1. 3 byte(s) at ROM offset(s) 0x2d530. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "fe7011ed1679d70e5688c724ddfdab0462da60c7d32be7133dfefa0c6cff468c",
        ips_sha256: "ae849db6b6bb8f79ddc364b8494308b8e22502ff57eb5145ca4cec0d0ee1c066",
        target_sha256: "53b3baf6de9c3f5215b2e9106905239fdd1828e358e42122335c4426302bea8f",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x02, 0xD5, 0x30, 0x00, 0x01, 0x01, 0x02, 0xD5, 0x32, 0x00, 0x02,
            0xA0, 0xE3, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "CZWJ-r0-9be497f5-dm0",
        title: "Debug menu enablement (CZWJ-r0-9be497f5-dm0)",
        description: "Makes a debug menu that retail code never requests reachable: mov r2, #2 -> mov r2, #0x0. 1 byte(s) at ROM offset(s) 0x8f3c. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "9be497f5be28265c01a39ea8895394550ace26fc114b7033ccf75eb52161baa4",
        ips_sha256: "c27c1d1f9c40810500a730657af9b17539eae1cd52e82f7abf3fb16172ea4e26",
        target_sha256: "3c52f0c2f7f06bf7eeaaf456efd99089ffedacd0a6172410f1da5305f6c179a0",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0x8F, 0x3C, 0x00, 0x01, 0x00, 0x45, 0x4F, 0x46,
        ],
    },
];

/// Look up a patch entry by its exact `id`.
pub fn find_by_id(id: &str) -> Option<&'static PatchEntry> {
    PATCHES.iter().find(|entry| entry.id == id)
}

/// Look up the first patch entry matching a base binary SHA-256 hex digest
/// (case-insensitive ASCII). Returns `None` for empty or unmatched digests.
pub fn find_by_base_sha256(sha256: &str) -> Option<&'static PatchEntry> {
    if sha256.is_empty() {
        return None;
    }
    PATCHES.iter().find(|entry| {
        !entry.base_sha256.is_empty() && entry.base_sha256.eq_ignore_ascii_case(sha256)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_patches_count() {
        assert_eq!(PATCHES.len(), 15);
    }

    #[test]
    fn test_patches_sorted_and_unique() {
        for pair in PATCHES.windows(2) {
            assert!(
                pair[0].id < pair[1].id,
                "PATCHES must be strictly sorted by id"
            );
        }
    }

    #[test]
    fn test_all_embedded_ips_headers_and_eof() {
        for entry in PATCHES {
            assert!(
                entry.ips_bytes.len() >= 8,
                "IPS payload too short for {}",
                entry.id
            );
            assert!(
                entry.ips_bytes.starts_with(b"PATCH"),
                "IPS payload missing PATCH header for {}",
                entry.id
            );
            assert!(
                entry.ips_bytes.ends_with(b"EOF"),
                "IPS payload missing EOF trailer for {}",
                entry.id
            );
        }
    }

    #[test]
    fn test_lookup_helpers() {
        assert!(find_by_id("__nonexistent_patch_id__").is_none());
        assert!(find_by_base_sha256("").is_none());
        for entry in PATCHES {
            assert_eq!(find_by_id(entry.id), Some(entry));
            if !entry.base_sha256.is_empty() {
                let found = find_by_base_sha256(entry.base_sha256);
                assert!(found.is_some());
            }
        }
    }
}
