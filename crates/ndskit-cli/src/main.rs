//! `ndskit` command line.
#![forbid(unsafe_code)]

use std::process::ExitCode;

use ndskit::rom::{release_key, Header};

fn info(path: &str) -> Result<(), String> {
    let image = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let h = Header::parse(&image).map_err(|e| format!("{path}: {e}"))?;
    let ok = |b: bool| if b { "ok" } else { "BAD" };
    println!("title        {}", h.title);
    println!(
        "game code    {} (family {})",
        h.game_code,
        h.header_family()
    );
    println!("maker        {}", h.maker_code);
    println!("revision     {}", h.revision);
    println!("unit code    0x{:02x}", h.unit_code);
    match h.capacity_bytes() {
        Some(c) => println!("capacity     {} MiB", c / (1024 * 1024)),
        None => println!("capacity     invalid shift {}", h.capacity_shift),
    }
    println!(
        "arm9         entry 0x{:08x} ram 0x{:08x} size {}",
        h.arm9.entry, h.arm9.ram_address, h.arm9.size
    );
    println!(
        "arm7         entry 0x{:08x} ram 0x{:08x} size {}",
        h.arm7.entry, h.arm7.ram_address, h.arm7.size
    );
    println!(
        "header crc   0x{:04x} {}",
        h.header_crc16,
        ok(h.header_crc16_ok)
    );
    println!(
        "logo crc     0x{:04x} {}",
        h.logo_crc16,
        ok(h.logo_crc16_ok)
    );
    println!("release key  {}", release_key(&h, &image));
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [cmd, path] if cmd == "info" => info(path),
        _ => Err("usage: ndskit info <rom.nds>".to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("{msg}");
            ExitCode::FAILURE
        }
    }
}
