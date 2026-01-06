use std::hint::black_box;

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};

use sockcan::prelude::{
    decode_raw_frame, generate_frame, CanAnyFrame, CanFrameRaw, CanJ1939Header, CanJ1939Info,
    CanProtoInfo, CanRecvInfo, SockCanCtrl, SockJ1939Filters,
};

fn bench_j1939_filters_check_frame_unknown_pgn(c: &mut Criterion) {
    let pgn: u32 = 123_456;
    let frame = [0xA0, 10, 1, 2, 3, 4, 5, 6];

    let filters = SockJ1939Filters::new();

    let recv = CanRecvInfo {
        proto: CanProtoInfo::J1939(CanJ1939Info {
            src: CanJ1939Header { name: 0, addr: 0x80 },
            dst: CanJ1939Header { name: 0, addr: 0xFF },
            pgn,
        }),
        stamp: 0,
        count: 8,
        iface: 0,
    };

    c.bench_function("j1939_filters_check_frame_unknown_pgn_alloc", |b| {
        b.iter(|| {
            let op = filters.check_frame(black_box(frame.as_slice()), black_box(&recv));
            black_box(op);
        });
    });
}

fn bench_can_frame_raw_new(c: &mut Criterion) {
    // Standard 11-bit identifier
    let canid_std: u32 = 0x123;
    let data_full = [0xDE, 0xAD, 0xBE, 0xEF, 0, 0, 0, 0];

    c.bench_function("CanFrameRaw::new_len8", |b| {
        b.iter(|| {
            let frame = CanFrameRaw::new(
                black_box(canid_std),
                black_box(8),
                black_box(0),
                black_box(0),
                black_box(data_full),
            );
            black_box(frame);
        });
    });

    c.bench_function("CanFrameRaw::new_len3", |b| {
        b.iter(|| {
            // Same ID, but only the first 3 bytes are considered as payload
            let frame = CanFrameRaw::new(
                black_box(canid_std),
                black_box(3),
                black_box(0),
                black_box(0),
                black_box([0xDE, 0xAD, 0xBE, 0, 0, 0, 0, 0]),
            );
            black_box(frame);
        });
    });
}

fn bench_generate_frame_classic_vs_fd(c: &mut Criterion) {
    let id = 0x7FF; // Max standard CAN ID

    let payload_8 = [0x11u8, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
    let payload_64 = [0xAAu8; 64];

    let mut group = c.benchmark_group("generate_frame");
    group.throughput(Throughput::Bytes(8));
    group.bench_function(BenchmarkId::new("classic", 8), |b| {
        b.iter(|| {
            let frame = generate_frame(black_box(id), black_box(&payload_8[..]))
                .expect("valid classic frame");
            black_box(frame);
        });
    });

    group.throughput(Throughput::Bytes(64));
    group.bench_function(BenchmarkId::new("fd", 64), |b| {
        b.iter(|| {
            let frame =
                generate_frame(black_box(id), black_box(&payload_64[..])).expect("valid FD frame");
            black_box(frame);
        });
    });
    group.finish();
}

fn bench_generate_frame_error_paths(c: &mut Criterion) {
    let id = 0x123;

    // 9 bytes: generate_frame should promote to FD and succeed
    let payload_promote_fd = [0u8; 9];
    // 65 bytes: FD build should fail (payload > 64 bytes)
    let payload_too_big_fd = [0u8; 65];

    // One-time correctness guards (kept out of the measured loop).
    assert!(generate_frame(id, &payload_promote_fd[..]).is_ok());
    assert!(generate_frame(id, &payload_too_big_fd[..]).is_err());

    c.bench_function("generate_frame_promotes_to_fd_9_bytes", |b| {
        b.iter(|| {
            let res = generate_frame(black_box(id), black_box(&payload_promote_fd[..]));
            let _ = black_box(res);
        });
    });

    c.bench_function("generate_frame_fd_payload_too_big_error", |b| {
        b.iter(|| {
            let res = generate_frame(black_box(id), black_box(&payload_too_big_fd[..]));
            let _ = black_box(res);
        });
    });
}

fn build_std_bytes() -> Vec<u8> {
    // Classic CAN: must be <= 8 bytes, otherwise generate_frame() returns FD.
    let data = [0u8, 1, 2, 3, 4, 5, 6, 7];
    let f = generate_frame(0x123, &data).unwrap();
    let CanAnyFrame::RawStd(raw) = f else { unreachable!() };

    let sz = core::mem::size_of_val(&raw.0);
    let mut buf = vec![0u8; sz];
    unsafe {
        core::ptr::copy_nonoverlapping(&raw.0 as *const _ as *const u8, buf.as_mut_ptr(), sz);
    }
    buf
}

fn build_fd_bytes() -> Vec<u8> {
    let data = [0xAAu8; 12];
    let f = generate_frame(0x123, &data).unwrap();
    let CanAnyFrame::RawFd(raw) = f else { unreachable!() };

    let sz = core::mem::size_of_val(&raw.0);
    let mut buf = vec![0u8; sz];
    unsafe {
        core::ptr::copy_nonoverlapping(&raw.0 as *const _ as *const u8, buf.as_mut_ptr(), sz);
    }
    buf
}

fn benchmark_frame_decode(c: &mut Criterion) {
    let std_buf = build_std_bytes();
    let fd_buf = build_fd_bytes();

    c.bench_function("decode_raw_frame (classic)", |b| {
        let count = std_buf.len() as isize;
        b.iter(|| {
            let f = decode_raw_frame(black_box(&std_buf), black_box(count));
            black_box(f);
        })
    });

    c.bench_function("decode_raw_frame (fd)", |b| {
        let count = fd_buf.len() as isize;
        b.iter(|| {
            let f = decode_raw_frame(black_box(&fd_buf), black_box(count));
            black_box(f);
        })
    });
}

criterion_group!(
    benches,
    bench_can_frame_raw_new,
    benchmark_frame_decode,
    bench_generate_frame_classic_vs_fd,
    bench_generate_frame_error_paths,
    bench_j1939_filters_check_frame_unknown_pgn
);
criterion_main!(benches);
