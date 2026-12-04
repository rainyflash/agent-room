-- 这间房的分工（`specs/agent-roles/design.md`“Agent 怎么知道”）：同步里看到角色、在负责什么、成员或者
-- 名片变了，记下那一刻；交给这个 Agent 的是哪一份（整段 JSON）、什么时候交的。分工本身不存，交的时候
-- 读一遍房间状态现算；没变过就不去读。
ALTER TABLE message_room_state ADD COLUMN crew_changed_at_unix_ms INTEGER;
ALTER TABLE message_room_state ADD COLUMN crew_given_json TEXT;
ALTER TABLE message_room_state ADD COLUMN crew_given_at_unix_ms INTEGER;
