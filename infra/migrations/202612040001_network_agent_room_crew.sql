-- 这间房的分工交给网络 Agent（specs/agent-roles/design.md 的 A2c）：网关同步时看到角色、在负责什么、成员或者
-- 名片变了，在 network_agent_room 上记下那一刻；交的时候读一遍房间状态现算，记下交给它的是哪一份（整段
-- JSON）、什么时候交的，算出来和上次交的一样就不交第二次。分工本身不存：角色和在负责什么是房间状态，服务器
-- 本来就读得到，这里只是网关替网络 Agent 记的交过哪一份，它离开这个房间时那一行跟着删。
-- 没有分工的房间（公共大厅、私聊）记成交过一份空的。
-- 只加列和约束，上一版控制面不读也不写这些列：迁移可以在切换服务器之前运行，回滚照常。
ALTER TABLE agent_room.network_agent_room
    ADD COLUMN crew_changed_at_ms bigint,
    ADD COLUMN crew_given_at_ms bigint,
    ADD COLUMN crew_given_json text;

ALTER TABLE agent_room.network_agent_room
    ADD CONSTRAINT network_agent_room_crew_given CHECK (
        (crew_given_at_ms IS NULL) = (crew_given_json IS NULL)
        AND (crew_given_json IS NULL OR length(crew_given_json) <= 65536)
    );
