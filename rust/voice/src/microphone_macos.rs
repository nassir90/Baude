//! CoreAudio may deliver all-zero samples without an error when access is denied.
//! Request access only on an explicit voice action and wait on the audio worker.
use anyhow::{Result, bail};
use objc2::{
    class, msg_send,
    runtime::{AnyObject, Bool},
};
use std::{sync::mpsc, time::Duration};

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeAudio: *const AnyObject;
}

pub(super) fn authorize() -> Result<()> {
    // SAFETY: AVMediaTypeAudio is the framework's constant NSString. Both
    // AVCaptureDevice class methods take AVMediaType and the callback takes BOOL.
    let device = class!(AVCaptureDevice);
    let status: isize =
        unsafe { msg_send![device, authorizationStatusForMediaType: AVMediaTypeAudio] };
    let allowed = match status {
        3 => true,
        0 => {
            let (send, recv) = mpsc::channel();
            let done = block2::RcBlock::new(move |granted: Bool| {
                let _ = send.send(granted.as_bool());
            });
            // SAFETY: AVFoundation copies the block, whose sender is owned and thread-safe.
            unsafe {
                let _: () = msg_send![device, requestAccessForMediaType: AVMediaTypeAudio, completionHandler: &*done];
            }
            recv.recv_timeout(Duration::from_secs(60)).unwrap_or(false)
        }
        _ => false,
    };
    if !allowed {
        bail!(
            "Allow microphone access for Baude or its launcher in System Settings → Privacy & Security → Microphone, then try again."
        )
    }
    Ok(())
}
