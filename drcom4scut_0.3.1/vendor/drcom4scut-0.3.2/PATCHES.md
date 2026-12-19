# Local v3 patch

## Windows 0.4.0 (local, unpublished)

The entries below describe the historical standalone executable through 0.3.12.
For 0.4.0 the library is linked directly into the GUI. CLI argument resolution
is feature-gated; GUI credentials are explicit per-session values. Packet.dll
is loaded from the system directory, with required and optional exports;
IP Helper adapter identities are matched to Packet device names. The original
kernel filter, EAP packet codec and UDP heartbeat codec remain in this crate.
Session owners cancel and join their worker groups; normal termination attempts
one final Logoff after normal sends are closed. No parent process watcher or
runtime core executable is required. Process termination, native driver faults,
and power loss cannot guarantee Logoff or GUI survival. The separate CLI build
is maintained by the new isolated `build-core.ps1` and is not a GUI build input.
Offline results and remaining live-network acceptance items are recorded in
`drcom4scut-rs/SINGLE_PROCESS_REPORT.md`.

Source: SeaLoong/drcom4scut commit `ef20ae5c71744eb9e096f5e586713490ba01f4ee` (crate 0.3.2).

Changes from that commit:

- `src/settings.rs`: credentials resolve in CLI, environment, YAML order using `DRCOM_USERNAME` and `DRCOM_PASSWORD`.
- `src/main.rs`: removed the startup statement that logged the resolved password in plaintext.
- `src/supervisor.rs`, `src/main.rs`, `src/eap/packet.rs`: when `DRCOM_PARENT_HANDLE` is present, a thread waits on that process and on `DRCOM_SHUTDOWN_EVENT`. Either signal sends one EAPOL-Logoff on a separate capture handle, bounded to one second, then exits. Direct CLI runs do not set the variables and keep the previous lifetime.

The GUI uses the environment variables and does not pass credentials as process arguments. `build-core.ps1` at the project root documents and reproduces the Windows x64 build input and command.

## 2026-09-25: UDP generation ownership and authentication invalidation

- Each UDP generation receives a dedicated EAP inbox. Subscribe/replay and publication share one mutex so a retired receiver cannot steal SUCCESS from a replacement.
- Cache the latest EAP state, including STOP/SLEEP/QUIT. Ordinary EAP failure and worker exit/panic invalidate cached SUCCESS.
- The UDP owner consumes EAP events directly. Login clears old checksum state, checks replay immediately, observes cancellation with bounded waits, and uses a monotonic 90-second deadline.
- Drop cancels and wakes parked workers; an idle sender checks cancellation every 200 ms. A blocked socket read retains its existing 30-second timeout.
- Offline regressions cover repeated generation replacement, concurrent subscribe/publication/invalidation, cached authentication, STOP/SLEEP/QUIT, checksum reuse, and idle-worker shutdown. Packet formats are unchanged.
- Windows error 10022 remains an unproven network/socket cause. This addresses the demonstrated recovery race, not every source of disconnects.

The root `build-core.ps1` now defaults to the native GUI resource, checks the built binary before replacing it, and retains the SDK/build cache. Pass `-Destination` for another target. Historical .NET embedded binaries are not replaced by default.

## Windows GUI v0.3.9: event-driven idle wait

- The EAP and UDP process loops wait for readiness rather than yielding and sleeping repeatedly. Existing packet and control handling order, retry counters, and log messages are unchanged. A 10 ms fallback still checks unexpected worker exits.
- Included in the embedded Windows v0.3.9 core. The core version remains 0.3.2; see the pinned binary hash in `build-core.ps1` and the GUI build documentation. Real-network reconnection, resume and CPU measurements remain unverified.

## Windows GUI v0.3.9 package refresh: EAP receive filtering

- Check the outer Ethernet type on the borrowed receive buffer; only `0x888e` frames are copied and queued to EAP. This matches the previous accept gate and does not add VLAN support. The destination address and full EAP checks remain downstream.
- A filtered frame is a successful read. Reset the consecutive receive-error counter and return to the worker lifecycle checks after every frame. Driver reads, retry behavior, all UDP logic and the independent EAPOL-Logoff sender are unchanged.
- Includes production tests with a fake data-link receiver for one read per iteration, short and VLAN frames, raw EAPOL preservation and timeout propagation. The public package does not include diagnostic control switches or BPF.

## 2026-11-24: Npcap kernel cBPF and event-driven read

- New Windows-only `src/npcap.rs` opens the loaded `Packet.dll` directly while keeping the `pnet::datalink` public channel types. `Device::with_ip_net` prefers it and falls back to the standard `pnet` channel if the optimized setup fails.
- `npcap` installs an 8-instruction outer-EtherType/destination-MAC cBPF before the driver copies traffic, uses a 64 KiB kernel/user buffer with `PacketSetMinToCopy(1)`, prefers `NDIS_PACKET_TYPE_DIRECTED|MULTICAST` and falls back to promiscuous mode, and disables NPF loopback best effort.
- When the cBPF is accepted and `PacketGetReadEvent` is available, the reader sets `PacketSetReadTimeout(-1)` and waits on the driver read event. A timeout only checks the stop wake event; it never issues an empty `PacketReceivePacket`. If the driver rejects the BPF program, the read event is missing, or the -1 timeout is rejected, the channel logs a warning and uses the legacy 250 ms read with the existing user-space outer `0x888e` gate.
- `PacketSetSnapLen` is not called; the BPF `RET #65535` controls the snapshot length. The `bpf_hdr` decoder validates every header and record against the received byte count.
- `Device::wake_receiver` is called on EAP stop, quit and `Drop`; `receive_eapol_frame` maps `Interrupted` to `Ok(None)`. Authentication packets, UDP heartbeats, the EAP state machine, GUI log strings and the independent Logoff sender are unchanged.
- Tests cover the Windows x64 ABI, the soft BPF interpreter (short, IPv4, VLAN, other-MAC and this-MAC EAPOL frames), record alignment with malformed tails, timeout handling and interrupted wake. On 2026-11-24 the local A1/B1/B2/A2 ABBA run (60 s each on a 100 Mbps link, 3.5 MiB/s single-stream) reduced NPF reads by ≥99.999%, read bytes by 99.9999%, `bs_capt` by ≥99.999% with zero drops, and core CPU by 92.4% / 95.2%; the 90 s cold start authenticated in 7.33 s, answered two EAP heartbeats and exited with code 0.
