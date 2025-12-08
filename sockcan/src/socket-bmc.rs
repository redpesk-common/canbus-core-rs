/*
 * Copyright (C) 2015-2023 IoT.bzh Company
 * Author: Fulup Ar Foll <fulup@iot.bzh>
 *
 * Redpesk interface code/config use MIT License and can be freely copy/modified even within proprietary code
 * License: $RP_BEGIN_LICENSE$ SPDX:MIT https://opensource.org/licenses/MIT $RP_END_LICENSE$
 *
 * References:
 *    https://www.kernel.org/doc/html/latest/networking/can.html#broadcast-manager-protocol-sockets-sock-dgram
 *    https://www.kernel.org/doc/html/latest/networking/can.html#broadcast-manager-receive-filter-timers
 *
*/

/*
 * Broadcast Manager (BCM) socket support for SocketCAN
 * ====================================================
 *
 * This module provides a safe(ish) Rust wrapper around the Linux SocketCAN
 * Broadcast Manager protocol (AF_CAN / SOCK_DGRAM / CAN_BCM). The BCM is a
 * small in-kernel engine that can:
 *
 * - Keep per-CAN-ID receive filters and cache the last seen frame
 * - Generate periodic timeouts and change notifications
 * - Throttle/pace notifications using kernel timers
 * - (Tx side) schedule/periodically send frames (not covered here yet)
 *
 * The code exposes:
 * - `SockCanBmc` trait, implemented by `SockCanHandle`, to open a BCM socket
 *   and to read decoded BCM messages (`get_bcm_frame()`).
 * - `SockBcmCmd` builder to configure RX filters (RxSetup / RxDelete), timers,
 *   multiplex filters, and to query BCM state (RxRead).
 * - `SockBcmMsg` which represents a message read from the BCM socket; it
 *   carries the decoded opcode, timestamp/interface info, and the underlying
 *   CAN frame (classic or FD) as a `CanAnyFrame`.
 *
 * ────────────────────────────────────────────────────────────────────────────
 * Typical workflow
 * ────────────────────────────────────────────────────────────────────────────
 * 1) Open a BCM socket bound to an interface:
 *
 *    let sock = SockCanHandle::open_bcm("vcan0", CanTimeStamp::CLASSIC)?;
 *
 * 2) Install one or more RX filters for specific CAN IDs:
 *
 *    SockBcmCmd::new(
 *        CanBcmOpCode::RxSetup,
 *        CanBcmFlag::RX_FILTER_ID | CanBcmFlag::SET_TIMER | CanBcmFlag::START_TIMER,
 *        0x118,
 *    )
 *    .set_timers(/* maxrate_ms */ 500, /* watchdog_ms */ 1000)
 *    .apply(&sock)?;
 *
 *    // Repeat for other CAN IDs if needed…
 *
 * 3) (Optional) Ask the kernel to return the currently cached frame/status:
 *
 *    SockBcmCmd::new(CanBcmOpCode::RxRead, CanBcmFlag::NONE, 0x118).apply(&sock)?;
 *
 * 4) Read BCM events in a loop:
 *
 *    loop {
 *        let msg = sock.get_bcm_frame();
 *        match msg.get_opcode() {
 *            CanBcmOpCode::RxChanged => { /* frame changed since last report */ }
 *            CanBcmOpCode::RxStatus  => { /* reply to RxRead, or announce/resume */ }
 *            CanBcmOpCode::RxTimeout => { /* watchdog fired (no frame within ival1) */ }
 *            CanBcmOpCode::RxSetup   => { /* setup acknowledgement */ }
 *            _ => { /* other / unsupported for now */ }
 *        }
 *    }
 *
 * ────────────────────────────────────────────────────────────────────────────
 * Opcodes implemented (RX side)
 * ────────────────────────────────────────────────────────────────────────────
 * - RxSetup   : install/replace a receive filter for a given CAN ID
 * - RxDelete  : remove a previously installed filter
 * - RxRead    : query the cached state for a CAN ID (BCM replies with RxStatus)
 * - RxStatus  : status reply (e.g., to RxRead or announce/resume)
 * - RxChanged : emitted when a frame differs from the cached one (maxrate gating applies)
 * - RxTimeout : emitted when no frame arrived within the watchdog interval
 *
 * TX opcodes (TxSetup, TxSend, …) are currently not implemented here.
 *
 * ────────────────────────────────────────────────────────────────────────────
 * Flags (subset)
 * ────────────────────────────────────────────────────────────────────────────
 * - RX_FILTER_ID       : filter by the exact CAN ID given in `can_id`
 * - FD_FRAME           : filter/operate on CAN FD frames (payload up to 64 bytes)
 * - RX_CHECK_DLC       : only notify when DLC changes (optional)
 * - RX_NO_AUTOTIMER    : disable automatic timers (rarely used)
 * - RX_ANNOUNCE_RESUME : request an immediate announce after (re)configuration
 * - SET_TIMER | START_TIMER : program and start BCM timers for this filter
 *
 * ────────────────────────────────────────────────────────────────────────────
 * Timers and their meaning
 * ────────────────────────────────────────────────────────────────────────────
 * The BCM uses two per-subscription timers encoded in `bcm_msg_head`:
 *
 * - ival1 (watchdog): if no frame is received for this CAN ID within ival1,
 *   the BCM emits `RxTimeout`.
 * - ival2 (maxrate): minimum interval between two change notifications.
 *   When frames change more frequently than ival2, notifications are throttled
 *   and only one `RxChanged` is emitted per ival2.
 *
 * In this wrapper:
 *   `.set_timers(rx_maxrate_ms, rx_watchdog_ms)` maps to:
 *     ival1 = rx_watchdog_ms
 *     ival2 = rx_maxrate_ms
 *
 * ────────────────────────────────────────────────────────────────────────────
 * Data model
 * ────────────────────────────────────────────────────────────────────────────
 * - `SockBcmMsg` holds:
 *     * opcode  : `CanBcmOpCode`
 *     * info    : `CanRecvInfo` (timestamp, iface index, recv count)
 *     * frame   : `CanAnyFrame` (RawStd/RawFd/None/Err)
 *
 *   Methods:
 *     - `get_opcode()` → BCM opcode
 *     - `get_stamp()`  → timestamp (µs or ns depending on configuration)
 *     - `get_iface()`  → interface index (use `SockCanHandle::get_ifname()` if needed)
 *     - `get_raw()`    → underlying `CanAnyFrame`
 *     - `get_id()` / `get_len()` / `get_data()` → convenience over `CanAnyFrame`
 *
 * The internal parsing carefully handles alignment/packing when reading kernel
 * structs: we copy bytes into properly aligned Rust types (or use unaligned reads
 * for header-only inspection), avoiding undefined behavior.
 *
 * ────────────────────────────────────────────────────────────────────────────
 * Safety & caveats
 * ────────────────────────────────────────────────────────────────────────────
 * - A `SockCanHandle` contains an optional callback (`RefCell<Box<dyn SockCanCtrl>>`)
 *   which is **not Send**; do not move a `SockCanHandle` across threads if that
 *   callback is set. For background readers, create the socket within the thread.
 * - For `RxSetup` with `RX_FILTER_ID`, do not also push frames/multiplex filters:
 *   they are mutually exclusive and rejected by `apply()`.
 * - For `RxRead`, do not include any frames; only the header is sent.
 * - When using `FD_FRAME`, you must not mix classic frames in the same command.
 *
 * ────────────────────────────────────────────────────────────────────────────
 * References (kernel docs)
 * ────────────────────────────────────────────────────────────────────────────
 * - Linux networking docs: CAN Broadcast Manager (SOCK_DGRAM, CAN_BCM)
 * - SocketCAN timestamping and ancillary data handling
 *
 * This implementation targets correctness and clear error messages first. It favors
 * explicit size checks, well-named conversions, and avoids assuming host/ABI layout.
 */

use bitflags::bitflags;

use super::cglue;
use crate::prelude::*;
use std::mem::{self};

bitflags! {
    /// Flags for the Linux SocketCAN Broadcast Manager (BCM).
    ///
    /// These flags are written into `bcm_msg_head.flags` and control how the
    /// in-kernel BCM engine behaves for a given subscription/job.
    ///
    /// **Timer mapping**
    /// - `SET_TIMER` tells the BCM to read `ival1`/`ival2` from the header
    ///   (watchdog/maxrate). In this crate, `.set_timers(maxrate_ms, watchdog_ms)`
    ///   fills those fields for you.
    /// - `START_TIMER` arms the timers immediately. Without it, the values are stored
    ///   but not running yet.
    ///
    /// **Classic vs FD**
    /// - Use `FD_FRAME` when the job operates on CAN FD frames (up to 64 bytes).
    ///   Do not mix classic frames and FD frames in the same command.
    ///
    /// **RX filtering**
    /// - `RX_FILTER_ID` selects an exact CAN identifier (no masks/multiplex list).
    ///   In our builder, it is **mutually exclusive** with providing explicit
    ///   frame/multiplex filters.
    ///
    /// **Typical combos**
    /// - RX with timers & announce:
    ///   `RX_FILTER_ID | SET_TIMER | START_TIMER | RX_ANNOUNCE_RESUME`
    /// - RX (FD) with timers:
    ///   `FD_FRAME | SET_TIMER | START_TIMER`
    #[derive(PartialEq, Eq, Debug)]
    pub struct CanBcmFlag: u32 {
        /// Read timers (`ival1`/`ival2`) from the header.
        /// Pair with [`START_TIMER`] to arm them.
        const SET_TIMER          = cglue::can_BCM_FLAG_x_SETTIMER;

        /// Arm the timers programmed by [`SET_TIMER`].
        /// Without this, timer values are stored but not started.
        const START_TIMER        = cglue::can_BCM_FLAG_x_STARTTIMER;

        /// **TX only**: generate events when the TX job’s loop/counter progresses.
        /// (Not used/implemented on the RX path in this crate.)
        const TX_COUNTEVT        = cglue::can_BCM_FLAG_x_TX_COUNTEVT;

        /// **TX only**: announce transmissions even when data did not change.
        /// (TX path not implemented here.)
        const TX_ANNOUNCE        = cglue::can_BCM_FLAG_x_TX_ANNOUNCE;

        /// **TX only**: copy the CAN ID from the first frame of the job.
        /// (TX path not implemented here.)
        const TX_CP_CAN_ID       = cglue::can_BCM_FLAG_x_TX_CP_CAN_ID;

        /// RX: use an exact CAN identifier (`head.can_id`) for this subscription.
        /// Mutually exclusive with pushing classic/FD frames as filters in the builder.
        const RX_FILTER_ID       = cglue::can_BCM_FLAG_x_RX_FILTER_ID;

        /// RX: only notify on DLC changes. Data changes with the same DLC
        /// will not trigger `RxChanged`.
        const RX_CHECK_DLC       = cglue::can_BCM_FLAG_x_RX_CHECK_DLC;

        /// RX: do not start automatic timers (rarely used). Typically you want
        /// `SET_TIMER | START_TIMER` instead.
        const RX_NO_AUTOTIMER    = cglue::can_BCM_FLAG_x_RX_NO_AUTOTIMER;

        /// RX: after `RxSetup`, force an immediate `RxStatus` (announce/resume)
        /// with the cached frame/status if available.
        const RX_ANNOUNCE_RESUME = cglue::can_BCM_FLAG_x_RX_ANNOUNCE_RESUME;

        /// **TX only**: reset the internal multi-index for multi-frame jobs.
        /// (TX path not implemented here.)
        const TX_RESET_MULTI_IDX = cglue::can_BCM_FLAG_x_TX_RESET_MULTI_IDX;

        /// RX: match Remote Transmission Request (RTR) frames for the given CAN ID.
        const RX_RTR_FRAME       = cglue::can_BCM_FLAG_x_RX_RTR_FRAME;

        /// Use CAN FD frames for this job (up to 64 bytes payload).
        /// Incompatible with classic frames in the same command.
        const FD_FRAME           = cglue::can_BCM_FLAG_x_FD_FRAME;

        /// No flags.
        const NONE               = 0;
    }
}

impl CanBcmFlag {
    #[must_use]
    pub fn check(flags: &CanBcmFlag, value: u32) -> bool {
        flags.bits() & value != 0
    }
}

impl CanBcmOpCode {
    /// Converts a raw numeric opcode into a typed `CanBcmOpCode`.
    ///
    /// # Parameters
    /// - `opcode`: Numeric value coming from user input or kernel headers.
    ///
    /// # Returns
    /// The corresponding strongly-typed `CanBcmOpCode`.
    ///
    /// # Errors
    /// Returns a `CanError` if:
    /// - the numeric value does not match any known BCM opcode (unsupported/unknown value);
    /// - the value is reserved or not available on this platform/kernel;
    /// - an internal conversion/check fails while validating the mapping.
    pub fn from(opcode: u32) -> Result<CanBcmOpCode, CanError> {
        let ope = match opcode {
            cglue::can_BCM_OPE_x_TX_SETUP => CanBcmOpCode::TxSetup,
            cglue::can_BCM_OPE_x_TX_DELETE => CanBcmOpCode::TxDelete,
            cglue::can_BCM_OPE_x_TX_READ => CanBcmOpCode::TxRead,
            cglue::can_BCM_OPE_x_TX_SEND => CanBcmOpCode::TxSend,
            cglue::can_BCM_OPE_x_TX_STATUS => CanBcmOpCode::TxStatus,
            cglue::can_BCM_OPE_x_TX_EXPIRED => CanBcmOpCode::TxExpired,
            cglue::can_BCM_OPE_x_RX_SETUP => CanBcmOpCode::RxSetup,
            cglue::can_BCM_OPE_x_RX_DELETE => CanBcmOpCode::RxDelete,
            cglue::can_BCM_OPE_x_RX_READ => CanBcmOpCode::RxRead,
            cglue::can_BCM_OPE_x_RX_STATUS => CanBcmOpCode::RxStatus,
            cglue::can_BCM_OPE_x_RX_TIMEOUT => CanBcmOpCode::RxTimeout,
            cglue::can_BCM_OPE_x_RX_CHANGED => CanBcmOpCode::RxChanged,
            _ => return Err(CanError::new("invalid-bcm-opcode", format!("value={opcode}"))),
        };
        Ok(ope)
    }

    #[must_use]
    pub fn as_u32(opcode: &CanBcmOpCode) -> u32 {
        match opcode {
            CanBcmOpCode::TxSetup => cglue::can_BCM_OPE_x_TX_SETUP,
            CanBcmOpCode::TxDelete => cglue::can_BCM_OPE_x_TX_DELETE,
            CanBcmOpCode::TxRead => cglue::can_BCM_OPE_x_TX_READ,
            CanBcmOpCode::TxSend => cglue::can_BCM_OPE_x_TX_SEND,
            CanBcmOpCode::TxStatus => cglue::can_BCM_OPE_x_TX_STATUS,
            CanBcmOpCode::TxExpired => cglue::can_BCM_OPE_x_TX_EXPIRED,
            CanBcmOpCode::RxSetup => cglue::can_BCM_OPE_x_RX_SETUP,
            CanBcmOpCode::RxDelete => cglue::can_BCM_OPE_x_RX_DELETE,
            CanBcmOpCode::RxRead => cglue::can_BCM_OPE_x_RX_READ,
            CanBcmOpCode::RxStatus => cglue::can_BCM_OPE_x_RX_STATUS,
            CanBcmOpCode::RxTimeout => cglue::can_BCM_OPE_x_RX_TIMEOUT,
            CanBcmOpCode::RxChanged => cglue::can_BCM_OPE_x_RX_CHANGED,
            CanBcmOpCode::Unknown => 0xFFFF,
        }
    }
}

struct CanBcmOneMsg(cglue::can_bcm_one_msg);
struct CanFdBcmOneMsg(cglue::canfd_bcm_one_msg);
struct CanBcmHeader(cglue::bcm_msg_head);

/// A decoded message coming from a SocketCAN Broadcast Manager (BCM) socket.
///
/// This struct is returned by [`SockCanBmc::get_bcm_frame`] and bundles:
/// - the **BCM opcode** that describes why the kernel notified us (e.g. `RxChanged`,
///   `RxStatus`, `RxTimeout`, …),
/// - the **reception metadata** (timestamp and interface index) in [`CanRecvInfo`],
/// - the **underlying CAN frame** (classic or FD) wrapped in [`CanAnyFrame`].
///
/// ## Semantics
/// - `opcode` tells you what kind of BCM event this is:
///   - `RxChanged`: cached frame changed and passed `ival2` (maxrate) throttling;
///   - `RxStatus` : status reply (e.g., to `RxRead`) or announce/resume after `RxSetup`;
///   - `RxTimeout`: no frame received within `ival1` (watchdog);
///   - `RxSetup`  : setup acknowledgement;
/// - `info.stamp` is the receive timestamp (µs or ns depending on your socket timestamp mode).
/// - `frame` can be:
///   - `CanAnyFrame::RawStd` (classical CAN),
///   - `CanAnyFrame::RawFd` (CAN FD),
///   - `CanAnyFrame::None(can_id)` when only a header was delivered (e.g. timeout),
///   - `CanAnyFrame::Err(err)` if decoding failed.
///
/// ## Example
/// ```no_run
/// # use sockcan::prelude::*;
/// # fn handle(sock: &SockCanHandle) {
/// let msg = sock.get_bcm_frame();
/// match msg.get_opcode() {
///     CanBcmOpCode::RxChanged => {
///         if let Ok(id) = msg.get_id() {
///             let _len = msg.get_len().unwrap_or(0);
///             let _data = msg.get_data().unwrap_or(&[]);
///             // process updated frame for `id`
///         }
///     }
///     CanBcmOpCode::RxStatus => {
///         // status / cached frame reply
///     }
///     CanBcmOpCode::RxTimeout => {
///         // watchdog fired for this CAN ID
///     }
///     _ => { /* ignore others for now */ }
/// }
/// # }
/// ```
pub struct SockBcmMsg {
    /// BCM operation code that triggered this notification
    /// (e.g. `RxChanged`, `RxStatus`, `RxTimeout`, `RxSetup`).
    opcode: CanBcmOpCode,

    /// Reception metadata: timestamp and interface index returned by the kernel.
    /// See [`CanRecvInfo`] for details.
    info: CanRecvInfo,

    /// The underlying CAN frame:
    /// - classical CAN (`RawStd`),
    /// - CAN FD (`RawFd`),
    /// - `None(can_id)` for header-only cases (e.g., timeout),
    /// - or `Err` if decoding failed.
    frame: CanAnyFrame,
}

impl SockBcmMsg {
    #[must_use]
    pub fn get_iface(&self) -> i32 {
        self.info.iface
    }

    #[must_use]
    pub fn get_opcode(&self) -> CanBcmOpCode {
        self.opcode
    }

    #[must_use]
    pub fn get_stamp(&self) -> u64 {
        self.info.stamp
    }

    #[must_use]
    pub fn get_raw(&self) -> &CanAnyFrame {
        &self.frame
    }
    /// Returns the payload length (DLC) of this BCM frame.
    ///
    /// The value is the number of data bytes carried by the frame
    /// (Classical CAN typically ≤ 8; CAN FD may be larger depending on flags/DLC).
    ///
    /// # Returns
    /// The payload length as `u8`.
    ///
    /// # Errors
    /// Returns a `CanError` if:
    /// - the underlying buffer is shorter than the reported DLC (truncated frame);
    /// - the DLC is out of range for the frame type (e.g., > 8 for Classical CAN, or
    ///   exceeds the supported maximum for CAN FD);
    /// - frame flags (e.g., FD/RTR) are inconsistent with the stored length;
    /// - the frame is uninitialized or otherwise malformed.
    pub fn get_len(&self) -> Result<u8, CanError> {
        self.frame.get_len()
    }

    /// Returns the CAN identifier (standard or extended) of this BCM frame.
    ///
    /// # Returns
    /// The 29-bit extended or 11-bit standard CAN identifier as `u32`.
    ///
    /// # Errors
    /// Returns a `CanError` if:
    /// - the frame header is missing or malformed (e.g., not enough bytes for an ID);
    /// - required flags (EFF/RTR/ERR) are inconsistent with the stored ID bits;
    /// - extracting or validating the identifier would overflow or violate bit-width constraints.
    pub fn get_id(&self) -> Result<u32, CanError> {
        self.frame.get_id()
    }
    /// Returns a borrowed view over the payload bytes of this BCM frame.
    ///
    /// # Returns
    /// A slice referencing the frame data (`&[u8]`).
    ///
    /// # Errors
    /// Returns a `CanError` if:
    /// - the underlying buffer is shorter than the reported DLC/length;
    /// - the frame is not initialized or contains an invalid layout (e.g., FD flag
    ///   without enough bytes);
    /// - an internal check fails while validating the slice boundaries.
    pub fn get_data(&self) -> Result<&[u8], CanError> {
        self.frame.get_data()
    }
}

/// High-level API for interacting with the Linux **Broadcast Manager** (BCM) over SocketCAN.
///
/// The trait exposes two core capabilities:
/// - opening a BCM socket bound to a given CAN interface, with a configurable timestamping mode;
/// - reading one decoded BCM message from that socket (header + optional CAN/CAN-FD frame).
///
/// Implemented by [`SockCanHandle`].
pub trait SockCanBmc {
    /// Opens a CAN BCM (Broadcast Manager) socket on the given interface with the
    /// requested timestamping mode.
    ///
    /// This is a convenience wrapper around `socket(AF_CAN, SOCK_DGRAM, CAN_BCM)` +
    /// interface resolution (`CanIFaceFrom<T>`) + `connect()` + `set_timestamp()`.
    ///
    /// # Type Parameters
    /// - `T`: type that can be converted into an interface index via `CanIFaceFrom<T>`
    ///   (e.g., `"can0"`, `"vcan0"`, or a numeric index).
    ///
    /// # Parameters
    /// - `candev`: Interface identifier (name or index).
    /// - `timestamp`: Desired timestamping behavior for received frames.
    ///
    /// # Returns
    /// A configured [`SockCanHandle`] ready to use with BCM operations.
    ///
    /// # Errors
    /// Returns a [`CanError`] if:
    /// - the socket cannot be created (e.g., OS does not support BCM or `socket()` fails);
    /// - binding to the interface fails (invalid interface name/index, permission error, or OS error);
    /// - required options cannot be applied via `setsockopt`/`set_timestamp()` (e.g., unsupported mode);
    /// - conversions of sizes/lengths fail validation (overflow/truncation);
    /// - `candev` cannot be converted by the `CanIFaceFrom<T>` implementation.
    fn open_bcm<T>(candev: T, timestamp: CanTimeStamp) -> Result<SockCanHandle, CanError>
    where
        SockCanHandle: CanIFaceFrom<T>;
    /// Reads **one** BCM event from the socket and returns it as a decoded [`SockBcmMsg`].
    ///
    /// ## Behavior
    /// - This call **blocks** until a BCM message is available (unless the socket is non-blocking).
    /// - The returned value bundles:
    ///   - the BCM opcode (`RxChanged`, `RxStatus`, `RxTimeout`, …),
    ///   - reception metadata (`iface` index, timestamp),
    ///   - and the underlying CAN/CAN-FD frame (or `None(can_id)` when only the header applies).
    ///
    /// ## Decoding rules
    /// - header + one `can_frame`  → classical CAN frame
    /// - header + one `canfd_frame`→ CAN FD frame
    /// - header only               → `CanAnyFrame::None(can_id)` (e.g., `RxTimeout`)
    ///
    /// ## Errors
    /// - Kernel/layout inconsistencies are reported as `CanAnyFrame::Err(_)` inside the message,
    ///   so this function itself does not return `Result`. Inspect `msg.get_raw()` if needed.
    ///
    /// ## Example
    /// ```no_run
    /// # use sockcan::prelude::*;
    /// # fn poll(sock: &SockCanHandle) {
    /// let msg = sock.get_bcm_frame();
    /// match msg.get_opcode() {
    ///     CanBcmOpCode::RxChanged => {
    ///         let _ = (msg.get_id(), msg.get_len(), msg.get_data());
    ///     }
    ///     CanBcmOpCode::RxTimeout => { /* watchdog */ }
    ///     _ => {}
    /// }
    /// # }
    /// ```
    fn get_bcm_frame(&self) -> SockBcmMsg;
}

impl SockCanBmc for SockCanHandle {
    /// Opens a Linux SocketCAN **Broadcast Manager** (BCM) socket and binds it to a CAN interface.
    ///
    /// This constructor wraps the sequence:
    /// 1) `socket(AF_CAN, SOCK_DGRAM, CAN_BCM)`
    /// 2) resolve interface (name or index) with `CanIFaceFrom<T>` → ifindex
    /// 3) `connect()` the BCM socket to that interface
    /// 4) apply the requested timestamping mode with `set_timestamp()`
    ///
    /// On success, it returns a `SockCanHandle` configured in **BCM** mode. The handle owns the file
    /// descriptor and closes it on `Drop`.
    ///
    /// # Type Parameters
    /// - `T`: anything that can be converted into an interface index via `CanIFaceFrom<T>`
    ///   (e.g., `&str` like `"can0"` / `"vcan0"`, or a numeric index).
    ///
    /// # Parameters
    /// - `candev`: Interface to bind to (name like `"vcan0"` or an index).
    /// - `timestamp`: Desired timestamping mode for received frames (e.g., classic µs vs. ns).
    ///
    /// # Returns
    /// A `SockCanHandle` ready for BCM operations (e.g., `SockBcmCmd::apply`, `get_bcm_frame()`).
    ///
    /// # Errors
    /// Returns [`CanError`] with:
    /// - `uid="fail-socketcan-open"` if `socket(AF_CAN, SOCK_DGRAM, CAN_BCM)` fails.
    /// - `uid="fail-socketcan-iface"` if the interface cannot be mapped/resolved.
    /// - `uid="fail-socketcan-connect"` if `connect()` to the CAN interface fails.
    /// - any error propagated by `set_timestamp(timestamp)` (e.g., timestamping unsupported).
    ///
    /// # Examples
    /// Basic usage with a virtual CAN bus:
    /// ```no_run
    /// use sockcan::prelude::*;
    ///
    /// # fn run() -> Result<(), CanError> {
    /// // Open a BCM socket on vcan0 with classic timestamping
    /// let sock = SockCanHandle::open_bcm("vcan0", CanTimeStamp::CLASSIC)?;
    ///
    /// // Install a simple RX subscription (exact ID + timers)
    /// SockBcmCmd::new(
    ///     CanBcmOpCode::RxSetup,
    ///     CanBcmFlag::RX_FILTER_ID | CanBcmFlag::SET_TIMER | CanBcmFlag::START_TIMER,
    ///     0x118,
    /// )
    /// .set_timers(/* maxrate_ms */ 500, /* watchdog_ms */ 1000)
    /// .apply(&sock)?;
    ///
    /// // Optionally read the cached status immediately
    /// SockBcmCmd::new(CanBcmOpCode::RxRead, CanBcmFlag::NONE, 0x118).apply(&sock)?;
    ///
    /// // Read one BCM event
    /// let msg = sock.get_bcm_frame();
    /// println!("opcode={:?} iface={} ts={}", msg.get_opcode(), msg.get_iface(), msg.get_stamp());
    /// # Ok(()) }
    /// ```
    ///
    /// # Notes
    /// - Requires a Linux kernel with SocketCAN and the BCM protocol enabled.
    /// - Opening CAN sockets may require appropriate permissions/capabilities on your system
    ///   (e.g., being in the `can` group or having `CAP_NET_RAW`).
    /// - The internal optional callback of `SockCanHandle` is **not `Send`**; do not move a
    ///   `SockCanHandle` with a set callback across threads. Create the socket in the reader thread
    ///   if you need background reads.
    fn open_bcm<T>(candev: T, timestamp: CanTimeStamp) -> Result<SockCanHandle, CanError>
    where
        SockCanHandle: CanIFaceFrom<T>,
    {
        let af_can: i32 = i32::try_from(cglue::can_SOCK_x_AF_CAN).unwrap_or(i32::MAX);
        let dgram: i32 = i32::try_from(cglue::can_SOCK_x_DGRAM).unwrap_or(i32::MAX);
        let bcm: i32 = i32::try_from(cglue::can_SOCK_x_BCM).unwrap_or(i32::MAX);
        let sockfd = unsafe { cglue::socket(af_can, dgram, bcm) };

        if sockfd < 0 {
            return Err(CanError::new("fail-socketcan-open", cglue::get_perror()));
        }

        let index = SockCanHandle::map_can_iface(sockfd, candev);
        if index < 0 {
            return Err(CanError::new("fail-socketcan-iface", cglue::get_perror()));
        }

        #[allow(invalid_value)]
        let mut canaddr: cglue::sockaddr_can = unsafe { std::mem::zeroed() };
        canaddr.can_family = u16::try_from(cglue::can_SOCK_x_AF_CAN).unwrap_or(u16::MAX);
        canaddr.can_ifindex = index;

        let sockaddr = cglue::__CONST_SOCKADDR_ARG {
            __sockaddr__: (&raw const canaddr).cast::<cglue::sockaddr>(),
        };
        let status = unsafe {
            cglue::connect(
                sockfd,
                sockaddr,
                cglue::socklen_t::try_from(mem::size_of::<cglue::sockaddr_can>()).unwrap(),
            )
        };
        if status < 0 {
            return Err(CanError::new("fail-socketcan-connect", cglue::get_perror()));
        }

        let mut sockcan = SockCanHandle { sockfd, callback: None, mode: SockCanMod::BCM };

        match sockcan.set_timestamp(timestamp) {
            Err(error) => return Err(error),
            Ok(_value) => {},
        }

        Ok(sockcan)
    }

    /// Reads exactly one BCM message, decodes the header to an opcode and, when present,
    /// decodes the attached `can_frame`/`canfd_frame` into a [`CanAnyFrame`].
    ///
    /// Blocks on a blocking socket until a message is available. On non-blocking sockets,
    /// follows the OS error/return semantics configured by the caller.
    fn get_bcm_frame(&self) -> SockBcmMsg {
        // Allocate an uninitialized byte buffer large enough for the largest BCM message.
        // We deliberately avoid zero-initializing here to not pay the extra memset(),
        // and we are careful to never read from bytes that were not written by recvmsg().
        let mut storage =
            core::mem::MaybeUninit::<[u8; core::mem::size_of::<CanFdBcmOneMsg>()]>::uninit();

        // Safe: `get_raw_frame` treats this as an opaque byte buffer and writes into it.
        let buffer: &mut [u8; core::mem::size_of::<CanFdBcmOneMsg>()] =
            unsafe { &mut *storage.as_mut_ptr() };

        // Read raw bytes from the socket into `buffer`.
        let info = self.get_raw_frame(buffer);

        // Precompute sizes in both usize (for copies) and isize (to compare with info.count).
        let sz_hdr_usize = core::mem::size_of::<CanBcmHeader>();
        let sz_std_usize = core::mem::size_of::<CanBcmOneMsg>();
        let sz_fd_usize = core::mem::size_of::<CanFdBcmOneMsg>();

        let sz_hdr = isize::try_from(sz_hdr_usize).unwrap_or(isize::MAX);
        let sz_std = isize::try_from(sz_std_usize).unwrap_or(isize::MAX);
        let sz_fd = isize::try_from(sz_fd_usize).unwrap_or(isize::MAX);

        // If we didn't even get a full header, we can't safely decode anything.
        if info.count < sz_hdr {
            return SockBcmMsg {
                opcode: CanBcmOpCode::Unknown,
                frame: CanAnyFrame::Err(CanError::new("bcm-invalid-frame", cglue::get_perror())),
                info,
            };
        }

        let base = buffer.as_ptr();

        // Now it's safe to read the header: we know at least `sz_hdr` bytes are initialized.
        #[allow(clippy::cast_ptr_alignment)]
        let header_for_opcode: CanBcmHeader =
            unsafe { core::ptr::read_unaligned(base.cast::<CanBcmHeader>()) };

        let opcode = match CanBcmOpCode::from(header_for_opcode.0.opcode) {
            Ok(v) => v,
            Err(_) => CanBcmOpCode::Unknown,
        };

        // Decode the payload without violating alignment rules.
        let can_any_frame = if info.count == sz_std {
            // Classic BCM one-message (non-FD). Copy into properly aligned storage.
            let mut tmp = core::mem::MaybeUninit::<CanBcmOneMsg>::uninit();
            unsafe {
                core::ptr::copy_nonoverlapping(base, tmp.as_mut_ptr().cast::<u8>(), sz_std_usize);
                let one_msg = tmp.assume_init();
                CanAnyFrame::from((&raw const one_msg.0.frame).cast::<CanFrameRaw>())
            }
        } else if info.count == sz_fd {
            // FD BCM one-message. Same strategy as above.
            let mut tmp = core::mem::MaybeUninit::<CanFdBcmOneMsg>::uninit();
            unsafe {
                core::ptr::copy_nonoverlapping(base, tmp.as_mut_ptr().cast::<u8>(), sz_fd_usize);
                let one_msg = tmp.assume_init();
                CanAnyFrame::from((&raw const one_msg.0.frame).cast::<CanFdFrameRaw>())
            }
        } else if info.count == sz_hdr {
            // Only a header received — reuse the header we already read.
            let header = header_for_opcode;
            CanAnyFrame::None(header.0.can_id)
        } else {
            // Unexpected size — return an error frame.
            CanAnyFrame::Err(CanError::new("bcm-invalid-frame", cglue::get_perror()))
        };

        SockBcmMsg { opcode, frame: can_any_frame, info }
    }
}

pub struct CanBcmMsg(cglue::can_bcm_msg);
impl CanBcmMsg {
    #[must_use]
    pub fn empty() -> CanBcmMsg {
        unsafe { mem::zeroed::<Self>() }
    }

    #[must_use]
    pub fn as_raw(&self) -> *mut std::ffi::c_void {
        (&raw const self.0).cast::<std::ffi::c_void>().cast_mut()
    }

    #[must_use]
    pub fn get_count(&self) -> u32 {
        self.0.head.count
    }

    #[must_use]
    pub fn get_id(&self) -> u32 {
        self.0.head.can_id
    }

    #[must_use]
    pub fn check_flags(&self, flags: &CanBcmFlag) -> bool {
        flags.bits() & self.0.head.flags != 0
    }
}

pub struct CanFdBcmMsg(cglue::canfd_bcm_msg);
impl CanFdBcmMsg {
    #[must_use]
    pub fn empty() -> CanFdBcmMsg {
        unsafe { mem::zeroed::<Self>() }
    }
    #[must_use]
    pub fn as_raw(&self) -> *mut std::ffi::c_void {
        (&raw const self.0).cast::<std::ffi::c_void>().cast_mut()
    }

    #[must_use]
    pub fn get_count(&self) -> u32 {
        self.0.head.count
    }
    #[must_use]
    pub fn get_id(&self) -> u32 {
        self.0.head.can_id
    }
    #[must_use]
    pub fn check_flags(&self, flags: &CanBcmFlag) -> bool {
        flags.bits() & self.0.head.flags != 0
    }
}

/// Builder for configuring and sending Broadcast Manager (BCM) commands.
///
/// A `SockBcmCmd` is a *one-shot* command you prepare (opcode + flags + filters),
/// then apply to a BCM socket with [`SockBcmCmd::apply`]. It covers RX-side
/// operations such as `RxSetup`, `RxDelete`, and `RxRead`.
///
/// ## Typical usage
/// ```no_run
/// # use sockcan::prelude::*;
/// # fn demo(sock: &SockCanHandle) -> Result<(), CanError> {
/// // Install a receive filter for exact CAN-ID 0x118 with timers:
/// SockBcmCmd::new(
///     CanBcmOpCode::RxSetup,
///     CanBcmFlag::RX_FILTER_ID | CanBcmFlag::SET_TIMER | CanBcmFlag::START_TIMER,
///     0x118,
/// )
/// .set_timers(/* maxrate_ms */ 500, /* watchdog_ms */ 1000)
/// .apply(sock)?;
///
/// // Query (read back) current cached status for 0x118:
/// SockBcmCmd::new(CanBcmOpCode::RxRead, CanBcmFlag::NONE, 0x118).apply(sock)?;
/// # Ok(()) }
/// ```
///
/// ## Validation rules (enforced by `apply`)
/// - **`RxSetup` + `RX_FILTER_ID`**: do **not** add frame/multiplex filters; the ID comes
///   from `canid`.
/// - **FD vs Classic**: when `FD_FRAME` is set, populate only `fdframes`; when not set,
///   populate only `frames`.
/// - **At least one filter**: `RxSetup` requires either `frames` (classic) or `fdframes` (FD)
///   unless `RX_FILTER_ID` is used (then `canid` is the filter).
/// - **`RxRead` / `RxDelete`**: must **not** include frames or multiplex filters (`muxid`).
///
/// ## Timers mapping
/// `.set_timers(rx_maxrate_ms, rx_watchdog_ms)` maps to:
/// - `ival1` = `rx_watchdog_ms` (watchdog → emits `RxTimeout`)
/// - `ival2` = `rx_maxrate_ms` (throttle for `RxChanged`)
pub struct SockBcmCmd {
    /// BCM operation to apply (e.g., `RxSetup`, `RxDelete`, `RxRead`).
    opcode: CanBcmOpCode,

    /// Bitflags controlling BCM behavior (e.g., `RX_FILTER_ID`, `FD_FRAME`,
    /// `SET_TIMER|START_TIMER`, `RX_ANNOUNCE_RESUME`, …).
    flags: CanBcmFlag,

    /// Watchdog interval in **milliseconds** (→ `ival1`).
    /// If no frame arrives within this interval, the BCM emits `RxTimeout`.
    rx_watchdog: u64,

    /// Max-rate/throttle interval in **milliseconds** (→ `ival2`).
    /// `RxChanged` notifications are emitted at most once per this interval.
    rx_maxrate: u64,

    /// Primary CAN identifier for the command.
    /// - With `RX_FILTER_ID` this is the exact CAN-ID filter for `RxSetup`.
    /// - Used as the target key for `RxRead` / `RxDelete`.
    canid: SockCanId,

    /// Classic CAN filter frames (11/29-bit) used when **not** setting `FD_FRAME`.
    /// Each entry is sent as part of the BCM message’s `frames[]`.
    frames: Vec<CanFrameRaw>,

    /// CAN FD filter frames used when `FD_FRAME` is set.
    /// Each entry is sent as part of the BCM message’s `fdframes[]`.
    fdframes: Vec<CanFdFrameRaw>,

    /// Optional multiplex filters (extra CAN-IDs) to include alongside the main `canid`.
    /// For classic mode, converted to empty classic frames; for FD mode, to empty FD frames.
    muxid: Vec<SockCanId>,
}

pub trait CanBcmAddFilter<T> {
    fn add_filter(&mut self, filter: T) -> &mut Self;
}

impl CanBcmAddFilter<SockCanId> for SockBcmCmd {
    fn add_filter(&mut self, filter: SockCanId) -> &mut Self {
        self.muxid.push(filter);
        self
    }
}

impl CanBcmAddFilter<CanFrameRaw> for SockBcmCmd {
    fn add_filter(&mut self, filter: CanFrameRaw) -> &mut Self {
        self.frames.push(filter);
        self
    }
}

impl CanBcmAddFilter<CanFdFrameRaw> for SockBcmCmd {
    fn add_filter(&mut self, filter: CanFdFrameRaw) -> &mut Self {
        self.fdframes.push(filter);
        self
    }
}

impl SockBcmCmd {
    #[must_use]
    pub fn new(opcode: CanBcmOpCode, flags: CanBcmFlag, canid: SockCanId) -> Self {
        // BCM filter have at least one filter
        SockBcmCmd {
            opcode,
            flags,
            canid,
            frames: Vec::new(),
            fdframes: Vec::new(),
            muxid: Vec::new(),
            rx_maxrate: 0,
            rx_watchdog: 0,
        }
    }

    /// Convenience: build a RxRead command for a single CAN-ID.
    #[must_use]
    pub fn rx_read(canid: SockCanId) -> Self {
        Self::new(CanBcmOpCode::RxRead, CanBcmFlag::NONE, canid)
    }

    /// Convenience: build a RxDelete command for a single CAN-ID.
    #[must_use]
    pub fn rx_delete(canid: SockCanId) -> Self {
        Self::new(CanBcmOpCode::RxDelete, CanBcmFlag::NONE, canid)
    }

    /// Convenience: build a RxSetup command with an exact CAN-ID (RX_FILTER_ID).
    /// Add timers/flags as needed with `.set_timers(...)` and OR de flags.
    #[must_use]
    pub fn rx_setup_exact(canid: SockCanId, extra: CanBcmFlag) -> Self {
        Self::new(CanBcmOpCode::RxSetup, extra | CanBcmFlag::RX_FILTER_ID, canid)
    }

    pub fn set_timers(&mut self, rx_maxrate: u64, rx_watchdog: u64) -> &mut Self {
        self.rx_watchdog = rx_watchdog;
        self.rx_maxrate = rx_maxrate;
        self
    }

    pub fn add_multiplex<T>(&mut self, filter: T) -> &mut Self
    where
        SockBcmCmd: CanBcmAddFilter<T>,
    {
        self.add_filter(filter);
        self
    }

    /// Push one classic CAN filter frame.
    pub fn push_std_filter(&mut self, frame: CanFrameRaw) -> &mut Self {
        self.frames.push(frame);
        self
    }

    /// Push one CAN FD filter frame.
    pub fn push_fd_filter(&mut self, frame: CanFdFrameRaw) -> &mut Self {
        self.fdframes.push(frame);
        self
    }

    /// Push one additional multiplex CAN-ID.
    pub fn push_mux_id(&mut self, canid: SockCanId) -> &mut Self {
        self.muxid.push(canid);
        self
    }

    fn msg_head(&self, head: &mut cglue::bcm_msg_head) {
        head.opcode = CanBcmOpCode::as_u32(&self.opcode);
        head.can_id = self.canid;
        head.flags = self.flags.bits();
        head.nframes = 0;

        if self.rx_watchdog > 0 {
            // Use clearer names to avoid similar-names lint and improve readability
            let wd_seconds = i64::try_from(self.rx_watchdog / 1000).unwrap_or(i64::MAX);
            let wd_microsec =
                i64::try_from((self.rx_watchdog * 1000) % 1_000_000).unwrap_or(i64::MAX);

            head.ival1 = cglue::bcm_timeval { tv_sec: wd_seconds, tv_usec: wd_microsec };
        }

        if self.rx_maxrate > 0 {
            // Same here: distinct, descriptive names
            let mr_seconds = i64::try_from(self.rx_maxrate / 1000).unwrap_or(i64::MAX);
            let mr_microsec =
                i64::try_from((self.rx_maxrate * 1000) % 1_000_000).unwrap_or(i64::MAX);

            head.ival2 = cglue::bcm_timeval { tv_sec: mr_seconds, tv_usec: mr_microsec };
        }
    }
    /// Applies the current BCM (Broadcast Manager) filter configuration to the given socket.
    ///
    /// This configures the underlying CAN BCM socket with the prepared filter set
    /// (standard/FD frames, masks, timers, and flags), replacing any previous configuration.
    ///
    /// # Parameters
    /// - `sock`: The target socket handle to configure.
    ///
    /// # Returns
    /// `Ok(())` on success.
    ///
    /// # Errors
    /// Returns a `CanError` if:
    /// - a system call fails (e.g., `socket`, `bind`, `setsockopt`, or `send`/`recvmsg`);
    /// - the filter set is empty or internally inconsistent (e.g., frame/mask count mismatch);
    /// - requested options are invalid for the platform or protocol (e.g., FD flags on a non-FD socket);
    /// - numeric conversions of sizes/lengths fail validation (truncation/overflow);
    /// - an internal borrow/state conflict prevents applying the configuration.
    pub fn apply(&mut self, sock: &SockCanHandle) -> Result<(), CanError> {
        match sock.mode {
            SockCanMod::BCM => {},
            _ => return Err(CanError::new("invalid-socketcan-mod", "not a BCM socketcan")),
        }

        // Safety net: never allow mixing classic and FD filter lists in the same command.
        if !self.frames.is_empty() && !self.fdframes.is_empty() {
            return Err(CanError::new(
                "invalid-socketcan-filter",
                "cannot mix classic (frames) and FD (fdframes) filters in the same command",
            ));
        }

        match self.opcode {
            CanBcmOpCode::RxSetup => {
                if CanBcmFlag::check(&CanBcmFlag::RX_FILTER_ID, self.flags.bits()) {
                    // En mode RX_FILTER_ID, on ne doit pas fournir de frames ni de mux ids
                    if !self.frames.is_empty()
                        || !self.fdframes.is_empty()
                        || !self.muxid.is_empty()
                    {
                        return Err(CanError::new(
                            "invalid-multiplex-filter",
                            "RX_FILTER_ID cannot be combined with frames or multiplex filters",
                        ));
                    }
                } else if CanBcmFlag::check(&CanBcmFlag::FD_FRAME, self.flags.bits()) {
                    if !self.frames.is_empty() {
                        return Err(CanError::new(
                            "invalid-socketcan-filter",
                            "BCM:FdFrame no std frame mask allowed",
                        ));
                    }
                    if self.fdframes.is_empty() {
                        return Err(CanError::new(
                            "invalid-socketcan-filter",
                            "BCM:FdFrame no filter defined",
                        ));
                    }
                } else if self.frames.is_empty() {
                    return Err(CanError::new(
                        "invalid-socketcan-filter",
                        "BCM:StdFrame no filter defined",
                    ));
                }
            },

            CanBcmOpCode::RxRead => {
                if !self.frames.is_empty() || !self.fdframes.is_empty() || !self.muxid.is_empty() {
                    return Err(CanError::new(
                        "invalid-bcm-operation",
                        "BCM:RxRead must not include frames or mux filters",
                    ));
                }
                let mut head: cglue::bcm_msg_head = unsafe { std::mem::zeroed() };
                self.msg_head(&mut head);

                // header-only read for a single CAN-ID
                head.flags |= CanBcmFlag::RX_FILTER_ID.bits();
                head.nframes = 0;
                head.count = 0;

                let buf = (&raw const head).cast::<::std::os::raw::c_void>();
                let len = core::mem::size_of::<cglue::bcm_msg_head>();
                let count = unsafe { cglue::write(sock.sockfd, buf, len) };
                let count_usize = usize::try_from(count).unwrap_or(usize::MAX);
                if count_usize != len {
                    return Err(CanError::new("fail-socketbcm-write", cglue::get_perror()));
                }
                return Ok(());
            },

            CanBcmOpCode::RxDelete => {
                if !self.frames.is_empty() || !self.fdframes.is_empty() || !self.muxid.is_empty() {
                    return Err(CanError::new(
                        "invalid-socketcan-filter",
                        "BCM:RxDelete must not include frames or mux filters",
                    ));
                }

                let mut head: cglue::bcm_msg_head = unsafe { std::mem::zeroed() };
                self.msg_head(&mut head);

                // explicit single-ID delete
                head.flags |= CanBcmFlag::RX_FILTER_ID.bits();
                head.nframes = 0;
                head.count = 0;

                let buf = (&raw const head).cast::<::std::os::raw::c_void>();
                let len = core::mem::size_of::<cglue::bcm_msg_head>();
                let count = unsafe { cglue::write(sock.sockfd, buf, len) };
                let count_usize = usize::try_from(count).unwrap_or(usize::MAX);
                if count_usize != len {
                    return Err(CanError::new("fail-socketbcm-write", cglue::get_perror()));
                }
                return Ok(());
            },

            // All other opcodes are not supported by this builder/apply path
            CanBcmOpCode::TxSetup
            | CanBcmOpCode::TxDelete
            | CanBcmOpCode::TxRead
            | CanBcmOpCode::TxSend
            | CanBcmOpCode::TxStatus
            | CanBcmOpCode::TxExpired
            | CanBcmOpCode::RxStatus
            | CanBcmOpCode::RxTimeout
            | CanBcmOpCode::RxChanged
            | CanBcmOpCode::Unknown => {
                return Err(CanError::new(
                    "invalid-bcm-operation",
                    "bcm operation not yet implemented in SockBcmCmd::apply",
                ));
            },
        }

        let (buffer_addr, buffer_len) =
            if CanBcmFlag::check(&CanBcmFlag::FD_FRAME, self.flags.bits()) {
                // fdcan can messages
                // SAFETY: canfd_bcm_msg est un POD C ; une init à zéro est valide pour cet appel.
                let mut bcm_msg: cglue::canfd_bcm_msg = unsafe { std::mem::zeroed() };
                self.msg_head(&mut bcm_msg.head);

                // Sécurité: vérifier la capacité du tableau C avant de copier
                let needed = self.fdframes.len().saturating_add(self.muxid.len());
                let max_fd = bcm_msg.fdframes.len();
                if needed > max_fd {
                    return Err(CanError::new(
                        "bcm-too-many-filters",
                        format!(
                            "FD filters+mux ids exceed capacity: needed={} max={}",
                            needed, max_fd
                        ),
                    ));
                }

                for idx in 0..self.fdframes.len() {
                    bcm_msg.fdframes[idx] = self.fdframes[idx].0;
                }

                for idx in 0..self.muxid.len() {
                    bcm_msg.fdframes[idx] = CanFdFrameRaw::empty(self.muxid[idx]).0;
                }

                bcm_msg.head.nframes =
                    u32::try_from(self.muxid.len().saturating_add(self.fdframes.len()))
                        .unwrap_or(u32::MAX);

                let buffer = (&raw const bcm_msg).cast::<::std::os::raw::c_void>();
                let len = core::mem::size_of::<cglue::bcm_msg_head>()
                    + (bcm_msg.head.nframes as usize) * core::mem::size_of::<cglue::canfd_frame>();
                (buffer, len)
            } else {
                // standard CAN messages
                // Initialize the struct to all zeros (safe, no UB)
                let mut bcm_msg: cglue::can_bcm_msg = unsafe { std::mem::zeroed() };
                // head is common to std and fd frames
                self.msg_head(&mut bcm_msg.head);

                // Sécurité: vérifier la capacité du tableau C avant de copier
                let needed = self.frames.len().saturating_add(self.muxid.len());
                let max_std = bcm_msg.frames.len();
                if needed > max_std {
                    return Err(CanError::new(
                        "bcm-too-many-filters",
                        format!(
                            "STD filters+mux ids exceed capacity: needed={} max={}",
                            needed, max_std
                        ),
                    ));
                }

                for idx in 0..self.frames.len() {
                    bcm_msg.frames[idx] = self.frames[idx].0;
                }

                for idx in 0..self.muxid.len() {
                    bcm_msg.frames[idx] = CanFrameRaw::empty(self.muxid[idx]).0;
                }

                // nframes for STD = classic frames + multiplex ids
                bcm_msg.head.nframes =
                    u32::try_from(self.muxid.len().saturating_add(self.frames.len()))
                        .unwrap_or(u32::MAX);

                let buffer = (&raw const bcm_msg).cast::<::std::os::raw::c_void>();
                // size for STD uses can_frame, not canfd_frame
                let len = core::mem::size_of::<cglue::bcm_msg_head>()
                    + (bcm_msg.head.nframes as usize) * core::mem::size_of::<cglue::can_frame>();
                (buffer, len)
            };

        let count = unsafe { cglue::write(sock.sockfd, buffer_addr, buffer_len) };
        let count_usize = usize::try_from(count).unwrap_or(usize::MAX);
        if count_usize != buffer_len {
            return Err(CanError::new("fail-socketbcm-write", cglue::get_perror()));
        }
        Ok(())
    }
}

// -----------------------------------------------------------------------------
// tests
// -----------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;

    fn open_or_skip(dev: &str) -> Result<SockCanHandle, ()> {
        match SockCanHandle::open_bcm(dev, CanTimeStamp::CLASSIC) {
            Ok(s) => Ok(s),
            Err(e) => {
                eprintln!("[socket-bmc] skipping test (cannot open {}): {}", dev, e);
                Err(())
            },
        }
    }

    /// RxRead/RxDelete should be accepted without frames/mux.
    #[test]
    fn bcm_rxread_rxdelete_header_only() -> Result<(), CanError> {
        let sock = match open_or_skip("vcan0") {
            Ok(s) => s,
            Err(_) => return Ok(()), // skip
        };

        // Create a minimal subscription for 0x118 so that RxRead/RxDelete are valid.
        SockBcmCmd::rx_setup_exact(0x118, CanBcmFlag::NONE).apply(&sock)?;

        // RxRead on 0x118
        SockBcmCmd::rx_read(0x118).apply(&sock)?;

        // RxDelete on 0x118
        SockBcmCmd::rx_delete(0x118).apply(&sock)?;

        Ok(())
    }

    /// RxSetup with exact ID + timers via helper.
    #[test]
    fn bcm_rxsetup_exact_with_timers() -> Result<(), CanError> {
        let sock = match open_or_skip("vcan0") {
            Ok(s) => s,
            Err(_) => return Ok(()), // skip
        };

        let flags =
            CanBcmFlag::SET_TIMER | CanBcmFlag::START_TIMER | CanBcmFlag::RX_ANNOUNCE_RESUME;
        SockBcmCmd::rx_setup_exact(0x123, flags)
            .set_timers(/* maxrate_ms */ 200, /* watchdog_ms */ 500)
            .apply(&sock)?;

        Ok(())
    }

    /// RxSetup classic: one std filter frame (no FD flag).
    #[test]
    fn bcm_rxsetup_classic_filter() -> Result<(), CanError> {
        let sock = match open_or_skip("vcan0") {
            Ok(s) => s,
            Err(_) => return Ok(()), // skip
        };

        // Build a classic command with one filter frame
        let mut cmd = SockBcmCmd::new(
            CanBcmOpCode::RxSetup,
            CanBcmFlag::SET_TIMER | CanBcmFlag::START_TIMER,
            0x321,
        );
        cmd.set_timers(100, 500)
            .push_std_filter(CanFrameRaw::empty(0x321))
            .push_mux_id(0x322); // optional extra CAN-ID
        cmd.apply(&sock)?;

        Ok(())
    }

    /// RxSetup FD: one fd filter frame (with FD_FRAME flag).
    #[test]
    fn bcm_rxsetup_fd_filter() -> Result<(), CanError> {
        let sock = match open_or_skip("vcan0") {
            Ok(s) => s,
            Err(_) => return Ok(()), // skip
        };

        let mut cmd = SockBcmCmd::new(
            CanBcmOpCode::RxSetup,
            CanBcmFlag::FD_FRAME | CanBcmFlag::SET_TIMER | CanBcmFlag::START_TIMER,
            0x512,
        );
        cmd.set_timers(100, 400)
            .push_fd_filter(CanFdFrameRaw::empty(0x512))
            .push_mux_id(0x513);
        cmd.apply(&sock)?;

        Ok(())
    }

    /// Mixing classic & FD filter lists in the same command must error.
    #[test]
    fn bcm_reject_mixing_std_and_fd_filters() -> Result<(), CanError> {
        let sock = match open_or_skip("vcan0") {
            Ok(s) => s,
            Err(_) => return Ok(()), // skip
        };

        let mut cmd = SockBcmCmd::new(CanBcmOpCode::RxSetup, CanBcmFlag::SET_TIMER, 0x700);
        cmd.push_std_filter(CanFrameRaw::empty(0x700));
        cmd.push_fd_filter(CanFdFrameRaw::empty(0x700));

        let err = cmd.apply(&sock).expect_err("mixing std & fd filters should fail");
        assert_eq!(err.get_uid(), "invalid-socketcan-filter");
        Ok(())
    }

    /// RxSetup with RX_FILTER_ID must reject additional frames/mux.
    #[test]
    fn bcm_rxsetup_exact_rejects_extras() -> Result<(), CanError> {
        let sock = match open_or_skip("vcan0") {
            Ok(s) => s,
            Err(_) => return Ok(()), // skip
        };

        let mut cmd = SockBcmCmd::rx_setup_exact(0x42, CanBcmFlag::SET_TIMER);
        cmd.push_std_filter(CanFrameRaw::empty(0x42)).push_mux_id(0x43);

        let err = cmd.apply(&sock).expect_err("RX_FILTER_ID must reject frames/mux");
        assert_eq!(err.get_uid(), "invalid-multiplex-filter");
        Ok(())
    }
}
