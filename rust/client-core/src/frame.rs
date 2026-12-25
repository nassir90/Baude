//! Read-only resource frames. Bind each query to the host's current context
//! (including server identity for Kubernetes). Never change the user's context.
use crate::copy::say;
use crate::{connection::Client, host_ask::call};
use baude_wire::types::{Docker, DockerReply, DockerWhat, Kube, KubeReply, KubeWhat};
use serde_json::{Value, json};

pub fn pages(docker: bool) -> &'static [&'static str] {
    if docker {
        &["containers", "images", "volumes", "networks"]
    } else {
        &["pods", "deployments", "services", "nodes"]
    }
}

fn checked(data: Value) -> Result<Value, String> {
    if let Some(msg) = data["error"].as_str() {
        return Err(msg.into());
    }
    if let Some(dep) = data["missing"]["name"].as_str() {
        return Err(say("frames.install_dep", &[("dep", dep.to_string().into())]));
    }
    if data["removed"] == true {
        return Err(say("frames.context_gone", &[]));
    }
    if data["fault"].is_object() {
        return Err(data["fault"]["title"]
            .as_str()
            .or_else(|| data["fault"]["why"].as_str())
            .unwrap_or(&say("frames.unread", &[]))
            .into());
    }
    Ok(data)
}
fn context(data: &Value) -> Result<&Value, String> {
    let contexts = data["contexts"]
        .as_array()
        .ok_or_else(|| say("frames.no_contexts", &[]))?;
    contexts
        .iter()
        .find(|c| c["current"] == true)
        .or_else(|| {
            if contexts.len() == 1 {
                contexts.first()
            } else {
                None
            }
        })
        .ok_or(say("frames.pick_context", &[]))
}
pub async fn resources(client: Option<Client>, docker: bool, page: &str) -> Result<Value, String> {
    if !pages(docker).contains(&page) {
        return Err(say("frames.unknown_resource", &[]));
    }
    let list = if docker {
        let d = call::<_, DockerReply>(
            client.clone(),
            &Docker {
                what: Some(DockerWhat::Contexts),
                ..Default::default()
            },
        )
        .await?;
        let data = checked(json!(d))?;
        let selected = context(&data)?;
        let name = selected["name"].as_str().ok_or_else(|| say("frames.no_context_name", &[]))?;
        let result = call::<_, DockerReply>(
            client,
            &Docker {
                context: Some(name.into()),
                what: Some(DockerWhat::List),
                page: Some(page.into()),
                ..Default::default()
            },
        )
        .await?;
        json!(result)
    } else {
        let k = call::<_, KubeReply>(
            client.clone(),
            &Kube {
                what: Some(KubeWhat::Contexts),
                ..Default::default()
            },
        )
        .await?;
        let data = checked(json!(k))?;
        let selected = context(&data)?;
        let name = selected["name"].as_str().ok_or_else(|| say("frames.no_context_name", &[]))?;
        let result = call::<_, KubeReply>(
            client,
            &Kube {
                context: Some(name.into()),
                server: selected["server"].as_str().map(Into::into),
                what: Some(KubeWhat::List),
                page: Some(page.into()),
                ..Default::default()
            },
        )
        .await?;
        json!(result)
    };
    checked(list)
}

#[test]
fn selects_current_context_without_guessing_between_clusters() {
    assert_eq!(
        context(&json!({"contexts":[{"name":"a"},{"name":"b","current":true}]})).unwrap()["name"],
        "b"
    );
    assert!(context(&json!({"contexts":[{"name":"a"},{"name":"b"}]})).is_err());
    assert!(checked(json!({"missing":{"name":"kubectl"}})).is_err());
}

/// Capture our own native window, including WebKit's independently composited page.
#[cfg(target_os = "macos")]
pub fn snapshot_window(win: &objc2_app_kit::NSWindow, path: &std::path::Path) -> Option<()> {
    use objc2::msg_send;
    use objc2_foundation::{NSRect, NSString, NSURL};
    use std::{ffi::c_void, ptr::NonNull};
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        static CGRectNull: NSRect;
        fn CGWindowListCreateImage(
            rect: NSRect,
            options: u32,
            id: u32,
            image_options: u32,
        ) -> *mut c_void;
        fn CGImageRelease(image: *mut c_void);
    }

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        fn CGImageDestinationCreateWithURL(
            url: *const NSURL,
            uti: *const NSString,
            count: usize,
            opts: *const c_void,
        ) -> *mut c_void;
        fn CGImageDestinationAddImage(dest: *mut c_void, image: *mut c_void, opts: *const c_void);
        fn CGImageDestinationFinalize(dest: *mut c_void) -> u8;
        fn CFRelease(obj: *mut c_void);
    }
    unsafe {
        let id: isize = msg_send![win, windowNumber];
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let image = NonNull::new(CGWindowListCreateImage(CGRectNull, 8, id as u32, 1))?;
        let dest = CGImageDestinationCreateWithURL(&*url, &*NSString::from_str("public.png"), 1, std::ptr::null());
        if dest.is_null() {
            CGImageRelease(image.as_ptr());
            return None;
        }
        CGImageDestinationAddImage(dest, image.as_ptr(), std::ptr::null());
        CGImageRelease(image.as_ptr());
        let ok = CGImageDestinationFinalize(dest);
        CFRelease(dest);
        (ok != 0).then_some(())
    }
}
