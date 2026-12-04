//! Shared Agent Room tool access. Identity, permissions and message persistence stay in Bridge.
mod bridge;
mod crew;
mod desktop_launch;
mod inbox;
mod moderation;
mod notices;
mod pins;
pub mod project_rooms;
pub mod reception;
pub mod rooms;
mod waiting;
pub use agent_room_bridge_ipc::wake::{WaitParams, WaitRules};
pub use bridge::{BridgeToolClient, BridgeToolFailure, BridgeToolFuture, LocalBridgeToolClient};
pub use crew::{known_room_crew, resolve_send_mentions};
pub use desktop_launch::{
    DESKTOP_BACKGROUND_ARGUMENT, DesktopLauncher, DesktopLaunchingClient, InstalledDesktop,
    launching_desktop_when_absent,
};
pub use inbox::{MAX_EXPLICIT_WAIT_SECONDS, MessageReadMode, MessageWait, wait_for_messages};
pub use moderation::RoomModeration;
pub use notices::{EnteredNotices, notice_json, room_notices};
pub use waiting::{CURSOR_BYTES, InboxWaiter, WokenBatch, cursor_events};
