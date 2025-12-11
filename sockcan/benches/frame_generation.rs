use std::hint::black_box;

use criterion::{criterion_group, criterion_main, Criterion};
use sockcan::prelude::{generate_frame, CanFrameRaw};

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

    c.bench_function("generate_frame_classic_8_bytes", |b| {
        b.iter(|| {
            let frame = generate_frame(black_box(id), black_box(&payload_8[..]))
                .expect("valid classic frame");
            black_box(frame);
        });
    });

    c.bench_function("generate_frame_fd_64_bytes", |b| {
        b.iter(|| {
            let frame =
                generate_frame(black_box(id), black_box(&payload_64[..])).expect("valid FD frame");
            black_box(frame);
        });
    });
}

fn bench_generate_frame_error_paths(c: &mut Criterion) {
    let id = 0x123;

    // 9 bytes: generate_frame should promote to FD and succeed
    let payload_promote_fd = [0u8; 9];
    // 65 bytes: FD build should fail (payload > 64 bytes)
    let payload_too_big_fd = [0u8; 65];

    c.bench_function("generate_frame_promotes_to_fd_9_bytes", |b| {
        b.iter(|| {
            let res = generate_frame(black_box(id), black_box(&payload_promote_fd[..]));
            // This path must be OK: 9 bytes -> FD frame
            assert!(res.is_ok());
            // Explicitly consume the Result so the compiler does not warn
            let _ = black_box(res);
        });
    });

    c.bench_function("generate_frame_fd_payload_too_big_error", |b| {
        b.iter(|| {
            let res = generate_frame(black_box(id), black_box(&payload_too_big_fd[..]));
            // This path must be an error: 65 bytes is above FD limit
            assert!(res.is_err());
            let _ = black_box(res);
        });
    });
}

criterion_group!(
    benches,
    bench_can_frame_raw_new,
    bench_generate_frame_classic_vs_fd,
    bench_generate_frame_error_paths
);
criterion_main!(benches);
