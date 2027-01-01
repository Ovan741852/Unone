//! Pictures of a game in the background. Apple's systems may take them when they run short of memory, where they would
//! otherwise end the app, and do not count them as the app's until then. Elsewhere they just stay.

/// Lets the system have `pictures`; the GPU must be through with them. False where it does not take any: the simulator of
/// an iPhone calls every picture taken from the start.
pub(crate) fn offer<'a>(pictures: impl Iterator<Item = &'a wgpu::Texture> + Clone) -> bool {
    let offers = pictures.clone().all(|picture| set(picture, KEEP_CURRENT) == NON_VOLATILE);
    for picture in pictures.filter(|_| offers) {
        set(picture, VOLATILE);
    }
    offers
}

/// Takes back what was offered. False when the system has taken one: then all have to be made again.
pub(crate) fn take_back<'a>(pictures: impl Iterator<Item = &'a wgpu::Texture>) -> bool {
    pictures.fold(true, |all, picture| set(picture, NON_VOLATILE) != EMPTY && all)
}

// MTLPurgeableState.
const KEEP_CURRENT: usize = 1;
const NON_VOLATILE: usize = 2;
const VOLATILE: usize = 3;
const EMPTY: usize = 4;

/// Says what it was before.
#[cfg(target_vendor = "apple")]
fn set(picture: &wgpu::Texture, state: usize) -> usize {
    // Safety: the handle is only borrowed, and nothing draws with the picture while its state changes.
    unsafe { picture.as_hal::<wgpu::hal::api::Metal>() }
        .map_or(NON_VOLATILE, |picture| unsafe { objc2::msg_send![picture.raw_handle(), setPurgeableState: state] })
}

#[cfg(not(target_vendor = "apple"))]
fn set(_: &wgpu::Texture, _: usize) -> usize {
    NON_VOLATILE
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn gpu_a_picture_the_system_took_is_missed() {
        let adapter = pollster::block_on(wgpu::Instance::default().request_adapter(&Default::default())).unwrap();
        let (device, _queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let pictures = [(); 3].map(|()| crate::staging::texture(&device, "picture", wgpu::TextureFormat::Rgba8Unorm, [64, 64], 1));
        assert!(offer(pictures.iter()));
        assert!(take_back(pictures.iter()));
        assert!(offer(pictures.iter()));
        set(&pictures[1], EMPTY);
        assert!(!take_back(pictures.iter()));
        assert!(take_back(pictures.iter()), "and then it is an empty picture, which can be filled again");
    }
}
