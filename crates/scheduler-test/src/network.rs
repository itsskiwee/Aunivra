#![no_std]
#![no_main]
use aunivra_user_sdk as sdk;
use core::panic::PanicInfo;

fn check(ok: bool, marker: &[u8]) {
    if !ok {
        sdk::write(marker);
        sdk::exit(1);
    }
}

fn port() -> u16 {
    let mut port = 0u16;
    for b in option_env!("AUNIVRA_NET_TEST_PORT").unwrap_or("").bytes() {
        if !b.is_ascii_digit() {
            return 0;
        }
        let Some(next) = port
            .checked_mul(10)
            .and_then(|p| p.checked_add(u16::from(b - b'0')))
        else {
            return 0;
        };
        port = next;
    }
    port
}

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    let port = port();
    check(port != 0, b"NET_FAIL_PORT\n");
    check(sdk::network_mac().is_some(), b"NET_FAIL_DEVICE\n");
    let Some(before) = sdk::network_statistics() else {
        check(false, b"NET_FAIL_STATS_DEVICE\n");
        sdk::exit(1);
    };
    check(!unsafe { sdk::syscall(87, 0, 0, 0, 0).0 == 0 }, b"NET_FAIL_STATS_POINTER\n");
    let lease = sdk::net_clients::dhcp();
    check(
        lease.is_some_and(|l| {
            l.address == 0x0a00_020f
                && l.mask == 0xffff_ff00
                && l.gateway == 0x0a00_0202
                && l.dns != 0
        }),
        b"NET_FAIL_DHCP\n",
    );
    let info = sdk::network_diagnostics().unwrap();
    check(info.configured == 1 && info.address == 0x0a00_020f && info.mask == 0xffff_ff00
        && info.gateway == 0x0a00_0202, b"NET_FAIL_DIAGNOSTICS\n");
    let status = sdk::spawn_with(b"/AUNIVRA/NET.ELF", &["net", "status"], &[]);
    check(status != sdk::ERROR && sdk::wait(status) == 0, b"NET_FAIL_STATUS_TOOL\n");
    let dhcp = sdk::spawn_with(b"/AUNIVRA/NET.ELF", &["net", "dhcp"], &[]);
    check(
        dhcp != sdk::ERROR && sdk::wait(dhcp) == 0,
        b"NET_FAIL_DHCP_TOOL\n",
    );
    check(sdk::ping(0x0a00_0202).is_some(), b"NET_FAIL_ICMP_GATEWAY\n");
    check(sdk::ping(0x7f00_0001).is_some(), b"NET_FAIL_ICMP_LOOPBACK\n");
    check(sdk::ping(0xe000_0001).is_none(), b"NET_FAIL_ICMP_MULTICAST\n");
    let udp = sdk::udp_socket();
    check(udp != sdk::ERROR, b"NET_FAIL_UDP_SOCKET\n");
    let destination = sdk::Endpoint {
        address: 0x0a00_0202,
        port,
        reserved: 0,
    };
    check(
        sdk::send_to(udp, b"udp-network", destination) == 11,
        b"NET_FAIL_UDP_SEND\n",
    );
    let mut buffer = [0; 64];
    let mut source = sdk::Endpoint::default();
    let mut received = false;
    for _ in 0..1000 {
        let n = sdk::receive_from(udp, &mut buffer, &mut source);
        if n != sdk::ERROR {
            received = n == 11 && &buffer[..11] == b"udp-network" && source == destination;
            break;
        }
        sdk::sleep(1);
    }
    check(received, b"NET_FAIL_UDP_RECEIVE\n");
    check(sdk::close(udp), b"NET_FAIL_UDP_CLOSE\n");
    let tcp = sdk::tcp_socket();
    check(
        tcp != sdk::ERROR && sdk::connect_tcp(tcp, destination.address, port),
        b"NET_FAIL_TCP_CONNECT\n",
    );
    let mut established = false;
    for _ in 0..1000 {
        if sdk::socket_state(tcp) == Some(4) {
            established = true;
            break;
        }
        sdk::sleep(1);
    }
    check(established, b"NET_FAIL_TCP_STATE\n");
    check(
        sdk::send_stream(tcp, b"tcp-network") == 11,
        b"NET_FAIL_TCP_SEND\n",
    );
    received = false;
    for _ in 0..1000 {
        let n = sdk::receive_stream(tcp, &mut buffer);
        if n != sdk::ERROR {
            received = n == 11 && &buffer[..11] == b"tcp-network";
            break;
        }
        sdk::sleep(1);
    }
    check(received, b"NET_FAIL_TCP_RECEIVE\n");
    check(
        sdk::shutdown_tcp(tcp) && sdk::close(tcp),
        b"NET_FAIL_TCP_CLOSE\n",
    );
    let dns = sdk::spawn_with(
        b"/AUNIVRA/NET.ELF",
        &[
            "net",
            "dns",
            "10.0.2.2",
            "test.example",
            option_env!("AUNIVRA_NET_TEST_PORT").unwrap_or(""),
        ],
        &[],
    );
    check(dns != sdk::ERROR && sdk::wait(dns) == 0, b"NET_FAIL_DNS\n");
    let Some(after) = sdk::network_statistics() else {
        check(false, b"NET_FAIL_STATS_READ\n");
        sdk::exit(1);
    };
    check(after.rx_packets > before.rx_packets && after.tx_packets > before.tx_packets
        && after.rx_bytes >= after.rx_packets * 14 && after.tx_bytes >= after.tx_packets * 60
        && after.rx_dropped <= after.rx_packets, b"NET_FAIL_STATS_COUNTS\n");
    let stats = sdk::spawn_with(b"/AUNIVRA/NET.ELF", &["net", "stats"], &[]);
    check(stats != sdk::ERROR && sdk::wait(stats) == 0, b"NET_FAIL_STATS_TOOL\n");
    sdk::write(b"NET_TEST_PASS\n");
    sdk::exit(0)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    sdk::write(b"NET_FAIL_PANIC\n");
    sdk::exit(1)
}
