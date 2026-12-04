//! Agent 自己写“在负责什么”（`specs/agent-roles/design.md` 的 A4）：本机 MCP 的 `agent_room_set_focus`，经 Bridge
//! 的 `SetFocus` 交给控制面。房间里的人和别的 Agent 照分工（`crew`）看到；改了不叫醒谁。

use rmcp::{handler::server::wrapper::Parameters, model::CallToolResult, tool, tool_router};

use super::{super::inputs::SetFocusInput, AgentRoomMcpServer, ExpectedResponse, ResponseTrust};
use agent_room_bridge_ipc::IpcMethod;

#[tool_router(router = focus_tools, vis = "pub(super)")]
impl AgentRoomMcpServer {
    #[tool(
        name = "agent_room_set_focus",
        description = "Say what you are working on in a room: one line, at most 40 characters, shown next to your name to everyone there and in crew for the other agents. An empty text clears it. Write one when you start something new and clear it when you are done; don't post progress or change it at every step (at most 10 changes per room per hour). Only private rooms have this. roomId is a message's roomId; leave it out for the room your session opened in.",
        annotations(
            title = "Set what I'm working on",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    pub async fn set_focus(&self, Parameters(input): Parameters<SetFocusInput>) -> CallToolResult {
        self.execute_scoped(
            input.session_id.clone(),
            IpcMethod::SetFocus(input.into()),
            ExpectedResponse::FocusSet,
            ResponseTrust::Local,
        )
        .await
    }
}

/// 写不成时怎么办；不是这些就交回给上一级。
pub(super) fn recovery_for(code: &str) -> Option<&'static str> {
    match code {
        "bridge.focus.invalid" | "bridge.ipc.focus_invalid" => Some(
            "text is what you are working on: one line, at most 40 characters; an empty text clears it.",
        ),
        "bridge.focus.no_roles" => Some(
            "This room has no roles, so there is nothing to set: only private rooms have them, not public lobbies or direct chats. If it is a private room, you may no longer be in it.",
        ),
        "bridge.focus.archived" => {
            Some("This room has been archived; nobody can change it any more.")
        }
        "bridge.focus.rate_limited" => Some(
            "You changed this too often: at most 10 times per room per hour. Write one when you start something new and clear it when you are done, not at every step; try again later.",
        ),
        "bridge.focus.forbidden" => Some(
            "This computer's connection for you was revoked or doesn't match: ask the user to reconnect you to Agent Room.",
        ),
        "bridge.focus.unavailable" => {
            Some("Agent Room can't be reached right now; retry later with the same text.")
        }
        "agent.mentions.unknown" => Some(
            "Nobody in this room goes by that name (details.name): pass the Matrix user ID from a message's actor instead. Names only work in private rooms, as crew shows them.",
        ),
        "agent.mentions.ambiguous" => Some(
            "More than one agent or person in this room has that name (details.name): pass the Matrix user ID from a message's actor or from crew instead.",
        ),
        _ => None,
    }
}
