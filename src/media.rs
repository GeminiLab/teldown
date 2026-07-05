use teloxide::types::{Message, MessageOrigin};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Photo,
    Video,
    Document,
}

impl MediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Photo => "photo",
            Self::Video => "video",
            Self::Document => "document",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaCandidate {
    pub added_by_user_id: i64,
    pub added_by_username: Option<String>,
    pub added_by_display_name: String,
    pub chat_id: i64,
    pub message_id: i64,
    pub media_group_id: Option<String>,
    pub forward_origin_type: Option<String>,
    pub forward_origin_id: Option<i64>,
    pub forward_origin_name: Option<String>,
    pub telegram_file_id: String,
    pub telegram_file_unique_id: String,
    pub media_kind: MediaKind,
    pub mime_type: Option<String>,
    pub original_file_name: Option<String>,
    pub file_size: Option<i64>,
}

pub fn is_supported_document_mime(mime: Option<&str>) -> bool {
    mime.is_some_and(|value| value.starts_with("image/") || value.starts_with("video/"))
}

pub fn extension_for_mime(mime: Option<&str>, kind: MediaKind) -> &'static str {
    match mime {
        Some("image/jpeg") | Some("image/jpg") => "jpg",
        Some("image/png") => "png",
        Some("image/gif") => "gif",
        Some("image/webp") => "webp",
        Some("video/mp4") => "mp4",
        Some("video/webm") => "webm",
        Some("video/quicktime") => "mov",
        _ => match kind {
            MediaKind::Photo => "jpg",
            MediaKind::Video => "mp4",
            MediaKind::Document => "bin",
        },
    }
}

pub fn extract_media_candidates(message: &Message) -> Vec<MediaCandidate> {
    let Some(owner) = owner_info(message) else {
        return Vec::new();
    };
    let base = CandidateBase {
        added_by_user_id: owner.user_id,
        added_by_username: owner.username,
        added_by_display_name: owner.display_name,
        chat_id: message.chat.id.0,
        message_id: i64::from(message.id.0),
        media_group_id: message.media_group_id().map(ToString::to_string),
        forward_origin: forward_origin_info(message.forward_origin()),
    };

    if let Some(photo) = message.photo().and_then(largest_photo) {
        return vec![base.into_candidate(
            photo.file.id.0.clone(),
            photo.file.unique_id.0.clone(),
            MediaKind::Photo,
            None,
            None,
            Some(i64::from(photo.file.size)),
        )];
    }

    if let Some(video) = message.video() {
        return vec![base.into_candidate(
            video.file.id.0.clone(),
            video.file.unique_id.0.clone(),
            MediaKind::Video,
            video.mime_type.as_ref().map(ToString::to_string),
            video.file_name.clone(),
            Some(i64::from(video.file.size)),
        )];
    }

    if let Some(document) = message.document() {
        let mime_type = document.mime_type.as_ref().map(ToString::to_string);
        if is_supported_document_mime(mime_type.as_deref()) {
            return vec![base.into_candidate(
                document.file.id.0.clone(),
                document.file.unique_id.0.clone(),
                MediaKind::Document,
                mime_type,
                document.file_name.clone(),
                Some(i64::from(document.file.size)),
            )];
        }
    }

    Vec::new()
}

fn largest_photo(photos: &[teloxide::types::PhotoSize]) -> Option<&teloxide::types::PhotoSize> {
    photos.iter().max_by_key(|photo| {
        let area = u64::from(photo.width) * u64::from(photo.height);
        (photo.file.size, area)
    })
}

#[derive(Debug, Clone)]
struct OwnerInfo {
    user_id: i64,
    username: Option<String>,
    display_name: String,
}

fn owner_info(message: &Message) -> Option<OwnerInfo> {
    let user = message.from.as_ref()?;
    let display_name = match &user.last_name {
        Some(last_name) => format!("{} {}", user.first_name, last_name),
        None => user.first_name.clone(),
    };

    Some(OwnerInfo {
        user_id: user.id.0 as i64,
        username: user.username.clone(),
        display_name,
    })
}

#[derive(Debug, Clone)]
struct ForwardOriginInfo {
    origin_type: String,
    origin_id: Option<i64>,
    origin_name: Option<String>,
}

fn forward_origin_info(origin: Option<&MessageOrigin>) -> Option<ForwardOriginInfo> {
    match origin? {
        MessageOrigin::User { sender_user, .. } => Some(ForwardOriginInfo {
            origin_type: "user".to_string(),
            origin_id: Some(sender_user.id.0 as i64),
            origin_name: Some(display_name(
                &sender_user.first_name,
                sender_user.last_name.as_deref(),
            )),
        }),
        MessageOrigin::HiddenUser {
            sender_user_name, ..
        } => Some(ForwardOriginInfo {
            origin_type: "hidden_user".to_string(),
            origin_id: None,
            origin_name: Some(sender_user_name.clone()),
        }),
        MessageOrigin::Chat { sender_chat, .. } => Some(ForwardOriginInfo {
            origin_type: "chat".to_string(),
            origin_id: Some(sender_chat.id.0),
            origin_name: sender_chat.title().map(ToString::to_string),
        }),
        MessageOrigin::Channel { chat, .. } => Some(ForwardOriginInfo {
            origin_type: "channel".to_string(),
            origin_id: Some(chat.id.0),
            origin_name: chat.title().map(ToString::to_string),
        }),
    }
}

fn display_name(first_name: &str, last_name: Option<&str>) -> String {
    match last_name {
        Some(last_name) => format!("{first_name} {last_name}"),
        None => first_name.to_string(),
    }
}

#[derive(Debug, Clone)]
struct CandidateBase {
    added_by_user_id: i64,
    added_by_username: Option<String>,
    added_by_display_name: String,
    chat_id: i64,
    message_id: i64,
    media_group_id: Option<String>,
    forward_origin: Option<ForwardOriginInfo>,
}

impl CandidateBase {
    fn into_candidate(
        self,
        telegram_file_id: String,
        telegram_file_unique_id: String,
        media_kind: MediaKind,
        mime_type: Option<String>,
        original_file_name: Option<String>,
        file_size: Option<i64>,
    ) -> MediaCandidate {
        MediaCandidate {
            added_by_user_id: self.added_by_user_id,
            added_by_username: self.added_by_username,
            added_by_display_name: self.added_by_display_name,
            chat_id: self.chat_id,
            message_id: self.message_id,
            media_group_id: self.media_group_id,
            forward_origin_type: self
                .forward_origin
                .as_ref()
                .map(|origin| origin.origin_type.clone()),
            forward_origin_id: self
                .forward_origin
                .as_ref()
                .and_then(|origin| origin.origin_id),
            forward_origin_name: self.forward_origin.and_then(|origin| origin.origin_name),
            telegram_file_id,
            telegram_file_unique_id,
            media_kind,
            mime_type,
            original_file_name,
            file_size,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{extension_for_mime, is_supported_document_mime, MediaKind};

    #[test]
    fn accepts_image_and_video_documents() {
        assert!(is_supported_document_mime(Some("image/jpeg")));
        assert!(is_supported_document_mime(Some("image/png")));
        assert!(is_supported_document_mime(Some("video/mp4")));
        assert!(is_supported_document_mime(Some("video/webm")));
    }

    #[test]
    fn rejects_non_media_documents() {
        assert!(!is_supported_document_mime(Some("application/pdf")));
        assert!(!is_supported_document_mime(Some("text/plain")));
        assert!(!is_supported_document_mime(None));
    }

    #[test]
    fn infers_extension_from_mime() {
        assert_eq!(
            extension_for_mime(Some("image/jpeg"), MediaKind::Document),
            "jpg"
        );
        assert_eq!(
            extension_for_mime(Some("image/png"), MediaKind::Document),
            "png"
        );
        assert_eq!(
            extension_for_mime(Some("video/mp4"), MediaKind::Video),
            "mp4"
        );
        assert_eq!(extension_for_mime(None, MediaKind::Photo), "jpg");
        assert_eq!(extension_for_mime(None, MediaKind::Document), "bin");
    }
}
