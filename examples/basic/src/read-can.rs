/*
 * Copyright (C) 2015-2023 IoT.bzh Company
 * Author: Fulup Ar Foll <fulup@iot.bzh>
 *
 * Redpesk interface code/config use MIT License and can be freely copy/modified even within proprietary code
 * License: $RP_BEGIN_LICENSE$ SPDX:MIT https://opensource.org/licenses/MIT $RP_END_LICENSE$
 *
 */
extern crate sockcan;
use env_logger::Env;
use sockcan::prelude::*;
use std::env;

fn main() -> Result<(), String> {
    // First argument = CAN interface name
    let args: Vec<String> = env::args().collect();

    let mut with_filters = false;
    let mut can_if: Option<&str> = None;
    for arg in args[1..].iter() {
        if arg == "--help" {
            println!("Arguments: [--with-filters] [can_interface]");
            println!("  --with-filters: add some example filters");
            return Ok(());
        }

        if arg == "--with-filters" {
            with_filters = true;
        } else {
            can_if = Some(arg);
        }
    }

    let can_if = can_if.unwrap_or(&"vcan0");

    println!("Using CAN interface {}", can_if);

    // Initialize logging backend for the `log` facade (idempotent).
    let env = Env::default().default_filter_or("info");
    let _ = env_logger::Builder::from_env(env).format_timestamp_millis().try_init();

    let sockfd = match SockCanHandle::open_raw(can_if, CanTimeStamp::CLASSIC) {
        Err(error) => return Err(format!("fail opening candev {error}")),
        Ok(value) => value,
    };

    if with_filters {
        println!("Enabling filters");
        if let Err(error) = SockCanFilter::new(0)
            .add_whitelist(0x257, &FilterMask::SFF_MASK)
            .add_whitelist(0x118, &(FilterMask::ERR_FLAG | FilterMask::SFF_MASK))
            .apply(&sockfd)
        {
            return Err(format!("raw-filter fail filter Error:{error}"));
        }
    }

    log::info!("Waiting for Raw CAN package");
    loop {
        let frame = sockfd.get_can_frame();
        let _frame_stamp = frame.get_stamp();
        let frame_data = frame.get_data();
        match frame.get_raw() {
            CanAnyFrame::RawFd(frame) => log::info!(
                "Received FdFrame {} {:X}  [{}] {}",
                can_if,
                frame.get_id(),
                frame.get_len(),
                frame_data
                    .unwrap()
                    .iter()
                    .map(|b| format!("{:02X}", b))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            CanAnyFrame::RawStd(frame) => log::info!(
                "Received StdFrame {} {:X}  [{}] {}",
                can_if,
                frame.get_id(),
                frame.get_len(),
                frame_data
                    .unwrap()
                    .iter()
                    .map(|b| format!("{:02X}", b))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            CanAnyFrame::Err(error) => {
                return Err(format!("fail reading candev: {error}"));
            },
            CanAnyFrame::None(canid) => log::debug!("Got timeout canid:{canid}"),
        }
    }
}
