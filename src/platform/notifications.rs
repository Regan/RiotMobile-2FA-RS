//! Native Windows 10/11 Toast notifications directly via `windows` 0.62 WinRT APIs.
//! Avoids legacy `winrt-notification` (which links ancient `windows 0.24` / `vertdll`).

use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::HSTRING;

use crate::version::APP_USER_MODEL_ID;

const POWERSHELL_AUMID: &str =
    r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe";

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub fn show_toast_notification(title: &str, body: &str) {
    let title = escape_xml(title);
    let body = escape_xml(body);
    std::thread::spawn(move || {
        let _ = send_toast_sync(&title, &body);
    });
}

fn send_toast_sync(title: &str, body: &str) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let xml_str = format!(
        r#"<toast duration="short"><visual><binding template="ToastGeneric"><text>{title}</text><text>{body}</text></binding></visual></toast>"#
    );
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml_str))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;

    let notifier =
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_USER_MODEL_ID))
            .or_else(|_| {
                ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(
                    POWERSHELL_AUMID,
                ))
            })?;
    notifier.Show(&toast)
}
