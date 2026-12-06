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
        id: "dm-04a8c14a",
        title: "Debug menu enablement (dm-04a8c14a)",
        description: "Makes a debug menu that retail code never requests reachable: mov r0, #8 -> mov r0, #0x1. 4 byte(s) at ROM offset(s) 0xa06d4. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "ed624cfde236aa64ba4158ac492487ec5e77ef2885699d069e28cb43e05ecbe5",
        ips_sha256: "850d0d1aa63150424f1b65ae31c5392a89da99b5a8954ce3560461f4c5a49886",
        target_sha256: "68b441378e17b9a8e5149107c18456146fcd39db6fa135e06a4777fa88009d5c",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x0A, 0x06, 0xD4, 0x00, 0x01, 0x01, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-06e185cb",
        title: "Debug menu enablement (dm-06e185cb)",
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
        id: "dm-0b2c331b",
        title: "Debug menu enablement (dm-0b2c331b)",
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
        id: "dm-0d88e5cf",
        title: "Debug menu enablement (dm-0d88e5cf)",
        description: "Makes a debug menu that retail code never requests reachable: mov r0, #0x14 -> mov r0, #0x18. 4 byte(s) at ROM offset(s) 0x4f1c. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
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
        id: "dm-0d9d9f9c",
        title: "Debug menu enablement (dm-0d9d9f9c)",
        description: "Forces the guard of a debug menu that retail never enables: initialized table word 0x2051c64: b8c70102 -> 34840102. 2 byte(s) at ROM offset(s) 0x348e2, 0x348e3. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "c44414f75daa128077bd4e0c95334c3eeda9ee4496c10c390c862d27fb9cab48",
        ips_sha256: "b2f4f9fc89558b4655754c5953dadafca85973f50e15e2101ca0e2a13acab201",
        target_sha256: "d545ea6e60d0c7f1e26425350c371dc6379c05e82937be299ce93d6c84eb3a3a",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x03, 0x48, 0xE2, 0x00, 0x02, 0x34, 0x84, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-16c72421",
        title: "Debug menu enablement (dm-16c72421)",
        description: "Makes a debug menu that retail code never requests reachable: literal-pool word 0x20016f8 read only by ldr r0, [pc, #0x20] at 0x20016d0: 0x301 -> 0x2. 4 byte(s) at ROM offset(s) 0x56f8. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "a619581fa91dd09f2bf2ae92f7783ded3feae77ac55f88d4899d9cb580a5247b",
        ips_sha256: "2bed85c3bf650c0197e24162585ac484ade5fad1629a15ff330f7117ff79803c",
        target_sha256: "4204996c0f67abdc66ad721becd1360812db43558850dbb57c6a98fbe1ca5889",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0x56, 0xF8, 0x00, 0x02, 0x02, 0x00, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-1ad14b70",
        title: "Debug menu enablement (dm-1ad14b70)",
        description: "Makes a debug menu that retail code never requests reachable: initialized table word 0x2089958: b4280102 -> 04d00102. 4 byte(s) at ROM offset(s) 0x8d958. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "18dfc83db745de7ac567f974711baa219cf2dfeb03e6c1c8123b2703c0254ea3",
        ips_sha256: "03093f3fe0f1b4d04a3c03b8f204a25e496321883bf10ae01b4301d509995f29",
        target_sha256: "5604f3526ddcb733a697ab785f273f713516f41bb46fc622420e2e379342b7df",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x08, 0xD9, 0x58, 0x00, 0x02, 0x04, 0xD0, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-1cea5a9d",
        title: "Debug menu enablement (dm-1cea5a9d)",
        description: "Makes a debug menu that retail code never requests reachable: initialized table word 0x206064c: 80621502 -> 54900102. 4 byte(s) at ROM offset(s) 0x6464c. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "8e2d08545e45f4902062516ecedcd2ef48ef836350949e6b449388e6b8d18ea9",
        ips_sha256: "ccfdede0fe8922ff38a1a6884144fbdf8fa4dda1feb5d151b400daef98ead81f",
        target_sha256: "9b1798ad5d6bd8fe9a9f3cc972827dfd02a82e6485fefb1df78a6f10ad55ad1d",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x06, 0x46, 0x4C, 0x00, 0x03, 0x54, 0x90, 0x01, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-28b9b3de",
        title: "Debug menu enablement (dm-28b9b3de)",
        description: "Makes a debug menu that retail code never requests reachable: initialized table word 0x205e514: c46b0202 -> 6cf70002. 4 byte(s) at ROM offset(s) 0x62514. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "260de129060776de74b058cddb1eb66b694ee00dd11a1ca81d28027ec2920c8f",
        ips_sha256: "449440bdea78c091ab988ee65f9ff25f84891e3597d9eae1c8d40d28a36a822f",
        target_sha256: "8a0f216dd05a77d46ba34f7c450ec76b6b967b92ae2981fc14b738eb444d4dd6",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x06, 0x25, 0x14, 0x00, 0x03, 0x6C, 0xF7, 0x00, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-3c8d1580",
        title: "Debug menu enablement (dm-3c8d1580)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 4 byte(s) at ROM offset(s) 0x5af8c. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "67ce68ef4970beb87d944615da7218e161103dc1452a402bbfb3a84dbde82cbd",
        ips_sha256: "abf90b502b1cef8834bfe7bd40bb57ccd3dd36aa826ad701ee274c2e17c220f2",
        target_sha256: "0e838fcd4a09ed217b24382a70c6b7a047d8ee50669c49f84e2b7c5e61789f03",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x05, 0xAF, 0x8C, 0x00, 0x01, 0x94, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-3e4769a1",
        title: "Debug menu enablement (dm-3e4769a1)",
        description: "Forces the guard of a debug menu that retail never enables: initialized table word 0x205234c: 24c80102 -> 80840102. 2 byte(s) at ROM offset(s) 0x34c60, 0x34c61. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "699e3c4fd38e4f6665c5f270716894bce564d785e79214fac34cc1321c755b19",
        ips_sha256: "5e0f1a5c3e892974c107bd4bdc74fa591bf988bbe1b99699fb5bc6d5b7513510",
        target_sha256: "3e8e87ae2d76a243d7068649969eec433a0183925d427d6056b45681af0dd718",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x03, 0x4C, 0x60, 0x00, 0x02, 0x80, 0x84, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-43f75e62",
        title: "Debug menu enablement (dm-43f75e62)",
        description: "Makes a debug menu that retail code never requests reachable: mov r0, #8 -> mov r0, #0x1. 4 byte(s) at ROM offset(s) 0x8a500. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "6480456d75db0aea7a11f58b458f5e3001d93664540fb171c84e6e3f559e8651",
        ips_sha256: "66c7548d92aabf7f0383faf2f7e8d4d491c675a472354f91b300527833c09ef2",
        target_sha256: "d8003f916670782ea54f72d20a77bfea344db919313251e0ffa4adc90cdd17f5",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x08, 0xA5, 0x00, 0x00, 0x01, 0x01, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-46987844",
        title: "Debug menu enablement (dm-46987844)",
        description: "Makes a debug menu that retail code never requests reachable: movne r1, #0xf -> movne r1, #0x2. 1 byte(s) at ROM offset(s) 0xcb2b. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "9450822c3dc34ed44b8b365d9e1f616b96c39d3f1eb17e25b52093927bc566f4",
        ips_sha256: "4eec510c73d01f53035ff51c6e9e71fd02296de5e1084de5c59ca136065eafe6",
        target_sha256: "0c3a15059b1dac6ab38648f0fc7f8918bdf5f0b0f77e68f35c8bc74e1c8c3527",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0xCB, 0x2B, 0x00, 0x01, 0x02, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-4ea5b761",
        title: "Debug menu enablement (dm-4ea5b761)",
        description: "Forces the guard of a debug menu that retail never enables: ldr r0, [r0, #0x14] -> mov r0, #0x1. 4 byte(s) at ROM offset(s) 0x2d530. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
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
        id: "dm-4eb7682d",
        title: "Debug menu enablement (dm-4eb7682d)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 4 byte(s) at ROM offset(s) 0x341dc. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "8f7fc221e850041393323b2357950fff266c233011aa6a2438c5d3dca707f2a6",
        ips_sha256: "8f5bbf995a32191fc71ed410352911f6e6f7e138c4d9cfb1581ca5ca75098be6",
        target_sha256: "6e21298051547f1c5cb9f5f194165c54e498fcf5abf5a5207885ee356ee73b47",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x03, 0x41, 0xDC, 0x00, 0x02, 0x46, 0xCB, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-51f60ced",
        title: "Debug menu enablement (dm-51f60ced)",
        description: "Makes a debug menu that retail code never requests reachable: initialized table word 0x2089958: b4280102 -> 38c80102. 4 byte(s) at ROM offset(s) 0x8d958. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "18dfc83db745de7ac567f974711baa219cf2dfeb03e6c1c8123b2703c0254ea3",
        ips_sha256: "4c124e942f62f661f145bf702de327e8095be326fef0139c1f09dff22accc393",
        target_sha256: "a46ccf346b8e19a6883cd3d877f43dd8c9701ce87db4287ada52b996ff72fab2",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x08, 0xD9, 0x58, 0x00, 0x02, 0x38, 0xC8, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-59745e43",
        title: "Debug menu enablement (dm-59745e43)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 4 byte(s) at ROM offset(s) 0x5bfc. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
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
        id: "dm-5aa35733",
        title: "Debug menu enablement (dm-5aa35733)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 4 byte(s) at ROM offset(s) 0x20ff8. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "44cafe372f351e29f6902b2049b3f01f3a9a2c3ac6ccadaffff1fc1884204150",
        ips_sha256: "7d2bf13063dc13b97d784c95e5c962e66a5562870a3f8fe01e4b93d6ba4f789a",
        target_sha256: "95f9780f075969869a2fae785815ca4975a3afabb7805d6b38144ee7a800fcfd",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x02, 0x0F, 0xF8, 0x00, 0x02, 0x22, 0x36, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-5aa3ed64",
        title: "Debug menu enablement (dm-5aa3ed64)",
        description: "Makes a debug menu that retail code never requests reachable: mov r0, #2 -> mov r0, #0xa. 1 byte(s) at ROM offset(s) 0x4ca4. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "c384e74b6ab74bb344335767698b7c67e13527047bcb20d43bb45648f2bb325c",
        ips_sha256: "f893b0b258342963b3fe7244273a72de4d05c13c4673ced8bbaf7591bdd72ce4",
        target_sha256: "6c8022a883b2ccd2199acb5e239230b98f08c5c4e8ed6257e9d74148d3bc963c",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0x4C, 0xA4, 0x00, 0x01, 0x0A, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-659f4b2a",
        title: "Debug menu enablement (dm-659f4b2a)",
        description: "Makes a debug menu that retail code never requests reachable: mov r3, #0x2e -> mov r3, #0x2. 4 byte(s) at ROM offset(s) 0x50770. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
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
        id: "dm-6a41fbb5",
        title: "Debug menu enablement (dm-6a41fbb5)",
        description: "Makes a debug menu that retail code never requests reachable: mov r1, #1 -> mov r1, #0x0. 4 byte(s) at ROM offset(s) 0x4b94. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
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
        id: "dm-741ca257",
        title: "Debug menu enablement (dm-741ca257)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 4 byte(s) at ROM offset(s) 0x3e010. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "a06612ece0b39d89680faacc2ab6259fc1c0914e13235137db5e40116bbd7b19",
        ips_sha256: "a442ad2145df8d86ce0a9cb7ab1c8bc482d10aa7bfd62f78e350317343690eb1",
        target_sha256: "30815b8d803bb70add6b331b1747ccdb7ecf8743d8a64d892af09f9a763c4765",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x03, 0xE0, 0x10, 0x00, 0x01, 0xE6, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-7a98daef",
        title: "Debug menu enablement (dm-7a98daef)",
        description: "Forces the guard of a debug menu that retail never enables: initialized table word 0x204b03c: e8d70102 -> 609b0102. 2 byte(s) at ROM offset(s) 0x31122, 0x31123. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "a1295d1da7b33f351dc1082dd0086928105c267fab8dd54762dd3a158f6d9411",
        ips_sha256: "d4a49d5a7d6ac16e82846c05576986e690e26867fc09263c19fc2a00571bb0c1",
        target_sha256: "c12c661cad98c2b8349315a586a921662b8ab58212c153d862ff3e801d723031",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x03, 0x11, 0x22, 0x00, 0x02, 0x60, 0x9B, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-7c315e10",
        title: "Debug menu enablement (dm-7c315e10)",
        description: "Makes a debug menu that retail code never requests reachable: movs r1, #0 -> mov r1, #0x1. 2 byte(s) at ROM offset(s) 0x60c6a. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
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
        id: "dm-8866d700",
        title: "Debug menu enablement (dm-8866d700)",
        description: "Makes a debug menu that retail code never requests reachable: initialized table word 0x203d1f8: e4e10302 -> 34c50302. 4 byte(s) at ROM offset(s) 0x411f8. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "4bdd63a90a112116fd2e70a2b2ea9f69e4a7a25000a3cbd047c5f15c00f1bb7d",
        ips_sha256: "56aa18824b12a10e003b941560f59eb986dd0c61c4c10e6c17ca3b4016cac33b",
        target_sha256: "78845c397dcde86dd2daf34b37bcce909787256b11eacab1241a5ac4cf88c49f",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x04, 0x11, 0xF8, 0x00, 0x02, 0x34, 0xC5, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-9b9040a9",
        title: "Debug menu enablement (dm-9b9040a9)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 4 byte(s) at ROM offset(s) 0x2d10c. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "820438b48efe001aa6971034f928440f6b68325c78ae21ca98bff277f584cfc6",
        ips_sha256: "fee198d240457531e93e934a711f410f3f832e0abe1f9bf6f65d3d346e8f052e",
        target_sha256: "49a5b3e1a9d0a691cf686899f9f9d83f657cbf2d85f4669ece7bdab249e84d41",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x02, 0xD1, 0x0C, 0x00, 0x02, 0x7E, 0xE7, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-9fa559eb",
        title: "Debug menu enablement (dm-9fa559eb)",
        description: "Makes a debug menu that retail code never requests reachable: mov r0, #8 -> mov r0, #0x1. 4 byte(s) at ROM offset(s) 0x9fed4. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "0b3c6c9f0287880249f04b032e4da0ccde1ce9e11cdf6bcf2fe77344a585cb5b",
        ips_sha256: "261d390a7fecf2a3c90b4bcec7794cfbc415e1e0c549d1994fda89a119690fda",
        target_sha256: "0498028d779519659963351bf1d0a75dab10fa6f44fb0f750452582c9a2ffcd3",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x09, 0xFE, 0xD4, 0x00, 0x01, 0x01, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-a2394d93",
        title: "Debug menu enablement (dm-a2394d93)",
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
        id: "dm-a7fe892f",
        title: "Debug menu enablement (dm-a7fe892f)",
        description: "Makes a debug menu that retail code never requests reachable: mov r0, #8 -> mov r0, #0x1. 4 byte(s) at ROM offset(s) 0x85214. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "7befdbe2cadcb428ccd1c413880ff8106058b9bb45260523f4f5ae3b1e8670a3",
        ips_sha256: "5ce3f55ad900b4b4bab83f3bf26c1a0c9a78493a327d2e6067d3305bb2a41eae",
        target_sha256: "e0ab43bb9f391435043a1a230b75bd5062a72eabc2f4a262c42a9482d55d08cb",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x08, 0x52, 0x14, 0x00, 0x01, 0x01, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-adab92e2",
        title: "Debug menu enablement (dm-adab92e2)",
        description: "Makes a debug menu that retail code never requests reachable: mov r1, #6 -> mov r1, #0x0. 4 byte(s) at ROM offset(s) 0x4b90. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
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
        id: "dm-ae29fbbb",
        title: "Debug menu enablement (dm-ae29fbbb)",
        description: "Makes a debug menu that retail code never requests reachable: mov r0, #8 -> mov r0, #0x1. 4 byte(s) at ROM offset(s) 0x9fcd4. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "585b99cf18e41ce1e754f55beecd9a7c6d8ce257dcfaa3f62e0580fb7fcbc65d",
        ips_sha256: "1e016f6410b37d0fbc8f3caa0a98f3f78daf0a04953e55ad1b47ef3e1a4252c4",
        target_sha256: "4426ac05fd01df061348b0c9f95ce637ba5bd901f2fe354e2f34919c38ead605",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x09, 0xFC, 0xD4, 0x00, 0x01, 0x01, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-b373ab61",
        title: "Debug menu enablement (dm-b373ab61)",
        description: "Forces the guard of a debug menu that retail never enables: ldr r0, [r0, #0x14] -> mov r0, #0x1. 4 byte(s) at ROM offset(s) 0x2d478. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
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
        id: "dm-b6105922",
        title: "Debug menu enablement (dm-b6105922)",
        description: "Makes a debug menu that retail code never requests reachable: initialized table word 0x2089958: b4280102 -> 20c20102. 4 byte(s) at ROM offset(s) 0x8d958. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "18dfc83db745de7ac567f974711baa219cf2dfeb03e6c1c8123b2703c0254ea3",
        ips_sha256: "b18a487507cb5adcf6d478be4240fb28a6de1155837a333ce5cbce71ad9e75c4",
        target_sha256: "cbe68ffc78e8f1a233078ff04d33a3e279c2ac2d3ccd36a30d632c25b65cf7dc",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x08, 0xD9, 0x58, 0x00, 0x02, 0x20, 0xC2, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-b87975fe",
        title: "Debug menu enablement (dm-b87975fe)",
        description: "Makes a debug menu that retail code never requests reachable: mov r2, #2 -> mov r2, #0x0. 4 byte(s) at ROM offset(s) 0x8f3c. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "9be497f5be28265c01a39ea8895394550ace26fc114b7033ccf75eb52161baa4",
        ips_sha256: "c27c1d1f9c40810500a730657af9b17539eae1cd52e82f7abf3fb16172ea4e26",
        target_sha256: "3c52f0c2f7f06bf7eeaaf456efd99089ffedacd0a6172410f1da5305f6c179a0",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0x8F, 0x3C, 0x00, 0x01, 0x00, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-b8fc01a7",
        title: "Debug menu enablement (dm-b8fc01a7)",
        description: "Makes a debug menu that retail code never requests reachable: mov r1, #0x14 -> mov r1, #0x1. 4 byte(s) at ROM offset(s) 0x9460c. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "2840a6b37846b723cef7661bf1e093282b4d6f32aed10d8525d764f8bc87e1dc",
        ips_sha256: "0111b010fa078310b01c8676eb3b7b5ec4ee7eaf48ef1fe861176d48ebbee705",
        target_sha256: "c5e3f7e6be1d14fc9ab5a8bec1a8645effa20e9dc44bd50f6ae9f0509f94201e",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x09, 0x46, 0x0C, 0x00, 0x01, 0x01, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-bd8a51bb",
        title: "Debug menu enablement (dm-bd8a51bb)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 2 byte(s) at ROM offset(s) 0xa297, 0xa298. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "43deda107d82e0683078f7a121de7c765f7b2ef0c3c06d789aa5159d322775b7",
        ips_sha256: "3cb3dada12a3ca2f6f3dc7c79ef460b20ec43c6e2896706edf3972164bbe71d3",
        target_sha256: "b3cd604e895292156c47efdc271262b6bcf20b287235f3669acf6d582637bb52",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0xA2, 0x97, 0x00, 0x02, 0x63, 0xBA, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-c1dadaf6",
        title: "Debug menu enablement (dm-c1dadaf6)",
        description: "Forces the guard of a debug menu that retail never enables: initialized table word 0x2051148: 70a60102 -> 346c0102. 2 byte(s) at ROM offset(s) 0x341f3, 0x341f4. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "6479b151e939fa0fdd51222681bd418a2d65251dc1d64d706725453b24feb9da",
        ips_sha256: "5dc22ce21b9a50bf95b1cc8e3da5531faf9990757112599e92db5d9b6981de85",
        target_sha256: "08262a4994e7fa938e6c9b9fd06f4fb255a95a76e283c1ccd12b08b4848dd619",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x03, 0x41, 0xF3, 0x00, 0x02, 0x34, 0x6C, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-c815ea57",
        title: "Debug menu enablement (dm-c815ea57)",
        description: "Makes a debug menu that retail code never requests reachable: mov r0, #8 -> mov r0, #0x1. 4 byte(s) at ROM offset(s) 0x9f4d4. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "24d9a9eedd59da032220edd0e1c65642682c708105a0868ad26908e77e77a911",
        ips_sha256: "3fdc31f0f19e9058573cf9b2b5ea30c89c42b8d2911b15094ee0a7fea9c57b71",
        target_sha256: "8d2bb5a24e58fa7ae5d3b73925ec5ac6dfcd8c13759a0aaba9633c4caa9689a1",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x09, 0xF4, 0xD4, 0x00, 0x01, 0x01, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-cc84191d",
        title: "Debug menu enablement (dm-cc84191d)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 4 byte(s) at ROM offset(s) 0x3420c. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "c4e1839587fb244fdde88319c170dcdae0675634d7f2e2b6ff753cda8de9522e",
        ips_sha256: "fcb1ec0532ef259e8a72c9343f97ef7276d01fc2b22fe9f9c0ce43b80cbce43a",
        target_sha256: "4e8603d3b6adede3605d6064d2cf8f55319d3256a3deb876c79802814be2a616",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x03, 0x42, 0x0C, 0x00, 0x02, 0x3A, 0xCB, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-d105a606",
        title: "Debug menu enablement (dm-d105a606)",
        description: "Makes a debug menu that retail code never requests reachable: mov r1, #0x14 -> mov r1, #0x1. 4 byte(s) at ROM offset(s) 0x934b4. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "b4c285268d95314e05ade2a88ffdf7a1d96ea80eefecc500a9c216b336009473",
        ips_sha256: "4798a019c971d0c70c0a1890e3db1258ce93bef9e8fd7d8d7d982b25a9052413",
        target_sha256: "9a4c03fe644e0dbe2190fcc6fb0e742716efd4031c5c0e7d8061d19d43fd6c00",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x09, 0x34, 0xB4, 0x00, 0x01, 0x01, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-d1a0bc83",
        title: "Debug menu enablement (dm-d1a0bc83)",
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
        id: "dm-d315ee1e",
        title: "Debug menu enablement (dm-d315ee1e)",
        description: "Makes a debug menu that retail code never requests reachable: mov r1, #0x14 -> mov r1, #0x1. 4 byte(s) at ROM offset(s) 0x934c4. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "b8afca06b40cdbf106bd3999a019451fe1a37154ede55e00725115719bd5b31d",
        ips_sha256: "3bdd8d65842aa6e90acd2ae43df7689a6f3b8d27a6bcc4f4d58848cedfc6d35f",
        target_sha256: "e007dec3ad8b28b697dd0b2b84941f899f5939689549a1fb352b0f6b2abfff05",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x09, 0x34, 0xC4, 0x00, 0x01, 0x01, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-d59a8120",
        title: "Debug menu enablement (dm-d59a8120)",
        description: "Forces the guard of a debug menu that retail never enables: initialized table word 0x204aa60: 58d00102 -> d0930102. 2 byte(s) at ROM offset(s) 0x30d9e, 0x30d9f. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "de7edca1b50e2a045185e8dd04d16480e7f7a0c5bddc09c1023d9ac29c8c3492",
        ips_sha256: "a4a7d22412acbf7119fa0d059da316b3574f4c777c0729752afb99c8a4a81c17",
        target_sha256: "63c66a3f3a0b03c43c7b9e973debaa07751d48b34ee5efe02c1938ae708a98a0",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x03, 0x0D, 0x9E, 0x00, 0x02, 0xD0, 0x93, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-db60d45d",
        title: "Debug menu enablement (dm-db60d45d)",
        description: "Makes a debug menu that retail code never requests reachable: mov r1, #6 -> mov r1, #0x0. 4 byte(s) at ROM offset(s) 0x4b90. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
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
        id: "dm-e82a39bf",
        title: "Debug menu enablement (dm-e82a39bf)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 2 byte(s) at ROM offset(s) 0xa297, 0xa298. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "43deda107d82e0683078f7a121de7c765f7b2ef0c3c06d789aa5159d322775b7",
        ips_sha256: "3cb3dada12a3ca2f6f3dc7c79ef460b20ec43c6e2896706edf3972164bbe71d3",
        target_sha256: "b3cd604e895292156c47efdc271262b6bcf20b287235f3669acf6d582637bb52",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0xA2, 0x97, 0x00, 0x02, 0x63, 0xBA, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-e8c0a896",
        title: "Debug menu enablement (dm-e8c0a896)",
        description: "Forces the guard of a debug menu that retail never enables: initialized table word 0x2046750: 3c7a0102 -> 685a0102. 2 byte(s) at ROM offset(s) 0x2e69b, 0x2e69c. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "83273bcb23affd2feb1c26b1509b422ddccb3d0805cc6cfb1c538308f05fe9cb",
        ips_sha256: "07dc0aa30b4aff9a93b4a72e39c6e15855066538b198aa704941073b20f7ff25",
        target_sha256: "44562c9496f51ad3904a6db7176f4a7350b2353a020c48649ef6fb31e0678558",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x02, 0xE6, 0x9B, 0x00, 0x02, 0x68, 0x5A, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-e946c8cd",
        title: "Debug menu enablement (dm-e946c8cd)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 4 byte(s) at ROM offset(s) 0x2b65c. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "85f114200ac7696a2b72340a6a409eda21e86853807f3d0fe61199240096c28c",
        ips_sha256: "e33af8164c075acc5a67db8d786ce6d59ae0021c8533da24793d28cb6de3a008",
        target_sha256: "440b1e952f50a110a48d27009a0903be3a581905274f8f0b4a1a757a850be2a8",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x02, 0xB6, 0x5C, 0x00, 0x02, 0xBF, 0xEA, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-e9e529c2",
        title: "Debug menu enablement (dm-e9e529c2)",
        description: "Makes a debug menu that retail code never requests reachable: mov r1, #1 -> mov r1, #0x0. 4 byte(s) at ROM offset(s) 0x4b94. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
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
        id: "dm-ed82b8f9",
        title: "Debug menu enablement (dm-ed82b8f9)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 4 byte(s) at ROM offset(s) 0x2b6c4. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "9f348aab38109a9400abc34e5c00040cdee184147dbd6c489c77e84c73d6a53a",
        ips_sha256: "f018e66b3d2076196a6c2bd5c95aca48d278dd8d39d416ad24d9ec0c5fd13f3d",
        target_sha256: "4f328acb248b1c51ec195ae4efe3b278765ec598a49ae5c0cab2ae8a42df0678",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x02, 0xB6, 0xC4, 0x00, 0x02, 0xE3, 0xEB, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-f5e23e90",
        title: "Debug menu enablement (dm-f5e23e90)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 4 byte(s) at ROM offset(s) 0x687c0. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "ae7ac7543d9da0ff3573305913f121d760a6eff728097f0a2bb58baf4681fe1f",
        ips_sha256: "b1489153db73f8eff0e761223ec2fcd54c4876e54e8cb812d4ef1285079ec413",
        target_sha256: "08c4e997174b0d11ed6f201c8afe45cbfecab02c65d8f17c37c466ea5524e15a",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x06, 0x87, 0xC0, 0x00, 0x01, 0xEE, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-f7c8d05b",
        title: "Debug menu enablement (dm-f7c8d05b)",
        description: "Makes a debug menu that retail code never requests reachable: code poke from hook 0. 4 byte(s) at ROM offset(s) 0x38030. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "8e8d529fae22e129e20ebbe739f8f7fd795c12fb96b99ba204f3d5177f47dd49",
        ips_sha256: "de7996dca96f3d429a8150b80ed50245312300a781880f5e0df383dd857da640",
        target_sha256: "d5caeafc79c4020abddc8dc5533bc9212a828a8026fe70a3d49f9e0436883543",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x03, 0x80, 0x30, 0x00, 0x02, 0x73, 0xA6, 0x45, 0x4F, 0x46,
        ],
    },
    PatchEntry {
        id: "dm-f8335366",
        title: "Debug menu enablement (dm-f8335366)",
        description: "Makes a debug menu that retail code never requests reachable: movne r1, #0xf -> movne r1, #0x2. 1 byte(s) at ROM offset(s) 0xcbf4. Verified in DeSmuME: patched ROM reaches the menu handler, retail ROM on the same input does not.",
        category: "debug-menu",
        base_sha256: "e4dbab34fdaedbcfc17e10e6482528fb69ad79d1e12660860e7690d5bc60ef44",
        ips_sha256: "69959953bbb45695474b22839819fcfd3e6bf99cb48143ff7caed6c32769cb55",
        target_sha256: "4c337323d6dee639047e46ac1fc7b25711379703282b13ad3a517810fa42a578",
        tags: &["nds", "debug-menu", "skeptic-confirmed", "counterfactual-verified", "proof-predicate+divergence"],
        ips_bytes: &[
            0x50, 0x41, 0x54, 0x43, 0x48, 0x00, 0xCB, 0xF4, 0x00, 0x01, 0x02, 0x45, 0x4F, 0x46,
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
        assert_eq!(PATCHES.len(), 52);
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
