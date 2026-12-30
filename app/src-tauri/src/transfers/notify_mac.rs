//! Notifications on macOS, by Apple's current API. The usual crates use one that macOS
//! has deprecated, which can file them under another app, where nothing shows.

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_foundation::{NSBundle, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest, UNUserNotificationCenter,
};

/// macOS asks the user for permission the first time.
pub fn show(title: &str, body: &str) {
    // Outside an app bundle (`tauri dev`) the notification center aborts.
    if !NSBundle::mainBundle().bundlePath().to_string().ends_with(".app") {
        return;
    }
    let (title, body) = (title.to_string(), body.to_string());
    let answered = RcBlock::new(move |allowed: Bool, _: *mut NSError| {
        if !allowed.as_bool() {
            return;
        }
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&title));
        content.setBody(&NSString::from_str(&body));
        // One identifier: a new notification takes the place of the last.
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str("transfers"), &content, None);
        UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, None);
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert, &answered);
}
