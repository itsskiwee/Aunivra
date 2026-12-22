#![no_std]
#![no_main]

use aunivra_user_sdk as sdk;
use core::panic::PanicInfo;

unsafe fn argument<'a>(pointer: *const u8) -> Option<&'a str> {
    if pointer.is_null() {
        return None;
    }
    for length in 0..=253 {
        if unsafe { pointer.add(length).read() } == 0 {
            let bytes = unsafe { core::slice::from_raw_parts(pointer, length) };
            return core::str::from_utf8(bytes).ok();
        }
    }
    None
}

fn decimal(mut number: u64) {
    let mut bytes = [0u8; 20];
    let mut start = bytes.len();
    loop {
        start -= 1;
        bytes[start] = b'0' + (number % 10) as u8;
        number /= 10;
        if number == 0 {
            break;
        }
    }
    sdk::write(&bytes[start..]);
}

fn address(value: u32) {
    for (index, octet) in value.to_be_bytes().into_iter().enumerate() {
        if index != 0 {
            sdk::write(b".");
        }
        decimal(u64::from(octet));
    }
}

fn port(text: &str) -> Option<u16> {
    let mut result = 0u16;
    for byte in text.bytes() {
        if !byte.is_ascii_digit() {
            return None;
        }
        result = result
            .checked_mul(10)?
            .checked_add(u16::from(byte - b'0'))?;
    }
    (result != 0).then_some(result)
}

fn usage() -> ! {
    sdk::write(b"usage: NET.ELF dhcp | dns <server> <name> [port] | ping <address> | stats | status\n");
    sdk::exit(2)
}

#[unsafe(no_mangle)]
pub extern "C" fn _start(argc: usize, argv: *const *const u8, _: *const *const u8) -> ! {
    if !(2..=5).contains(&argc) || argv.is_null() {
        usage();
    }
    let get = |index: usize| unsafe { argument(argv.add(index).read()) };
    match get(1) {
        Some("dhcp") if argc == 2 => {
            let Some(lease) = sdk::net_clients::dhcp() else {
                sdk::write(b"DHCP lease failed\n");
                sdk::exit(1);
            };
            for (label, value) in [
                (b"address ".as_slice(), lease.address),
                (b"mask ", lease.mask),
                (b"gateway ", lease.gateway),
                (b"dns ", lease.dns),
            ] {
                sdk::write(label);
                address(value);
                sdk::write(b"\n");
            }
            sdk::write(b"lease seconds ");
            decimal(u64::from(lease.seconds));
            sdk::write(b"\n");
        }
        Some("status") if argc == 2 => {
            let Some(info) = sdk::network_diagnostics() else { sdk::exit(1); };
            sdk::write(b"configured "); decimal(info.configured); sdk::write(b"\n");
            for (label, value) in [(b"address ".as_slice(), info.address), (b"mask ", info.mask),
                                    (b"gateway ", info.gateway)] {
                sdk::write(label); address(value as u32); sdk::write(b"\n");
            }
            for (label, value) in [(b"sockets ".as_slice(), info.sockets), (b"neighbors ", info.neighbors),
                                   (b"pending packets ", info.pending_packets), (b"pending pings ", info.pending_pings)] {
                sdk::write(label); decimal(value); sdk::write(b"\n");
            }
        }
        Some("stats") if argc == 2 => {
            let Some(stats) = sdk::network_statistics() else {
                sdk::write(b"Network interface unavailable\n");
                sdk::exit(1);
            };
            for (label, value) in [
                (b"rx packets ".as_slice(), stats.rx_packets), (b"rx bytes ", stats.rx_bytes),
                (b"rx dropped ", stats.rx_dropped), (b"tx packets ", stats.tx_packets),
                (b"tx bytes ", stats.tx_bytes), (b"tx dropped ", stats.tx_dropped),
            ] {
                sdk::write(label);
                decimal(value);
                sdk::write(b"\n");
            }
        }
        Some("ping") if argc == 3 => {
            let Some(target) = get(2).and_then(sdk::net_clients::ipv4) else { usage(); };
            let Some(elapsed) = sdk::ping(target) else {
                sdk::write(b"ICMP echo failed\n");
                sdk::exit(1);
            };
            sdk::write(b"round trip ns ");
            decimal(elapsed);
            sdk::write(b"\n");
        }
        Some("dns") if argc == 4 || argc == 5 => {
            let Some(server) = get(2).and_then(sdk::net_clients::ipv4) else {
                usage();
            };
            let Some(name) = get(3) else {
                usage();
            };
            let dns_port = if argc == 5 {
                let Some(value) = get(4).and_then(port) else {
                    usage();
                };
                value
            } else {
                53
            };
            let Some(result) = sdk::net_clients::resolve_at(server, dns_port, name) else {
                sdk::write(b"DNS lookup failed\n");
                sdk::exit(1);
            };
            address(result);
            sdk::write(b"\n");
        }
        _ => usage(),
    }
    sdk::exit(0)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    sdk::exit(1)
}
