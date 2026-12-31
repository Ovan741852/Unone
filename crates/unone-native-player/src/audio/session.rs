//! How an iPhone treats a game's sound.
//!
//! An app that says nothing has the sound of a tool: gone while the ring switch is off, however loud the volume. A game is
//! heard whenever the volume is up, like a film. The player's own music goes on beside it.

/// Before the output opens. A host app that chose a category itself keeps it.
#[cfg(target_os = "ios")]
pub fn heard_in_silent_mode() {
    use objc2_avf_audio::{AVAudioSession, AVAudioSessionCategoryOptions, AVAudioSessionCategoryPlayback, AVAudioSessionCategorySoloAmbient};
    // SAFETY: the session and the names of its categories are there for the whole life of the process, and any thread may ask.
    let set = unsafe {
        let (Some(untouched), Some(playback)) = (AVAudioSessionCategorySoloAmbient, AVAudioSessionCategoryPlayback) else { return };
        let session = AVAudioSession::sharedInstance();
        if &*session.category() != untouched {
            return;
        }
        session.setCategory_withOptions_error(playback, AVAudioSessionCategoryOptions::MixWithOthers)
    };
    if let Err(error) = set {
        eprintln!("NATIVE_AUDIO_SESSION: the game is silent while the phone is: {error}");
    }
}

/// Everywhere else a game is heard as loud as the volume says.
#[cfg(not(target_os = "ios"))]
pub fn heard_in_silent_mode() {}
