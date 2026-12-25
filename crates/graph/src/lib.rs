mod client;
mod cloud_files;
mod content;
mod error;
mod files;
mod library;
mod mail; // fork: mail
mod mailbox;
mod models;
mod outgoing;
mod page;
mod people;
mod profile;
mod tabs;
mod target;
mod urls;
mod writes;

pub use client::{BATCH_SIZE, Graph, MESSAGE_PAGE_SIZE};
pub use cloud_files::{CloudFile, QuickSite};
pub use error::{Error, Result};
pub use files::{
    DOWNLOAD_CHUNK_BYTES, DriveFolder, Recipient, SharedFile, UPLOAD_CHUNK_BYTES,
    UploadDestination, UploadedFile, chunk_range_at, chunk_ranges, download_ranges, etag_guid,
    next_expected_start, percent_done, share_id,
};
pub use library::DriveEntry;
// fork: mail
pub use mail::{
    ATTACHMENT_INLINE_LIMIT, DraftContent, Importance, MAIL_PAGE_SIZE, MAIL_SCOPE, MAIL_SEND_SCOPE,
    MailAddress, MailAttachment, MailBody, MailChange, MailDeltaPage, MailDraft, MailFolder,
    MailMessage, MailUpdate, MessageState, ReplyKind, WELL_KNOWN_FOLDERS, WellKnownFolder,
    graph_time, parse_attachments, parse_body, parse_delta_page, parse_draft, parse_folders,
    parse_message, parse_search,
};
pub use mailbox::{
    MailboxWorkingHours, OutlookCategory, parse_master_categories, parse_working_hours,
    working_hours_body,
};
pub use models::{
    Attachment, Body, Channel, Chat, ChatViewpoint, Identity, Member, Mention, Message,
    OnlineMeetingInfo, Photo, Presence, Reaction, Sender, Tag, Team, UNKNOWN_USER_NAME, User,
};
pub use outgoing::{
    FileReference, HostedImage, KeptAttachment, MentionTarget, MessageExtras, OutgoingMention,
    hosted_image_order,
};
pub use page::Page;
pub use profile::{OrgPerson, ProfileDetails, UserProfile};
pub use target::MessageTarget;
