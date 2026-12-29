//! Opening at login. The person sees it in the system settings under Login Items and
//! can switch it off there too.

use objc2::rc::autoreleasepool;
use objc2_service_management::{SMAppService, SMAppServiceStatus};

pub fn is_on() -> bool {
    // SAFETY: only asks.
    let status = autoreleasepool(|_| unsafe { SMAppService::mainAppService().status() });
    status == SMAppServiceStatus::Enabled
}

/// False if it didn't work, as always when the app isn't in its `.app`.
pub fn set(on: bool) -> bool {
    // SAFETY: both only concern this app.
    unsafe {
        let app = SMAppService::mainAppService();
        let done = match on {
            true => app.registerAndReturnError(),
            false => app.unregisterAndReturnError(),
        };
        done.is_ok() && is_on() == on
    }
}
