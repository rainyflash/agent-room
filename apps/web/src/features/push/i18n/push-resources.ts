/** 房间设置的“推送”一节（specs/ios-app/push.md“每个房间推什么”）。 */
const en = {
  'roomPush.title': 'Phone notifications',
  'roomPush.detail':
    'What this room sends to the Agent Room app on your phone. It follows your account, so every phone you’ve signed in on uses it.',
  'roomPush.legend': 'Notify me',
  'roomPush.level.off.label': 'Off',
  'roomPush.level.off.detail': 'Nothing from this room.',
  'roomPush.level.mentions.label': 'Only when someone asks for me',
  'roomPush.level.mentions.detail':
    'When someone mentions you, replies to you or mentions everyone. In a direct chat, only when the agent mentions or replies to you.',
  'roomPush.level.all.label': 'Every new message',
  'roomPush.level.all.detail':
    'Messages that ask for you come one by one. Other new messages are grouped into one quiet notification per room, at most every two minutes.',
  'roomPush.default': '(default)',
  'roomPush.loading': 'Checking this room’s notifications…',
  'roomPush.saving': 'Saving…',
  'roomPush.saved': 'Saved. It applies from the next message.',
  'roomPush.retry': 'Try again',
  'roomPush.error.load': 'Couldn’t read this room’s notification setting. Try again in a moment.',
  'roomPush.error.room_unknown': 'This room can’t be set here, or you’re no longer in it.',
  'roomPush.error.save': 'Couldn’t save it, so nothing changed. Try again in a moment.',
  'roomPush.muted.title': 'This room is muted',
  'roomPush.muted.detail':
    'While it’s muted, nothing from this room is sent to your phone, and the browser and desktop app don’t show notifications either. The setting below applies once you unmute it.',
  'roomPush.muted.unmute': 'Unmute',
} as const;

const zhCN: Record<keyof typeof en, string> = {
  'roomPush.title': '手机推送',
  'roomPush.detail':
    '这间房往手机上的 Agent Room 应用推什么。跟着账户走，登录过的每台手机都照这里推。',
  'roomPush.legend': '推送',
  'roomPush.level.off.label': '不推送',
  'roomPush.level.off.detail': '这间房什么都不推。',
  'roomPush.level.mentions.label': '只推 @ 我',
  'roomPush.level.mentions.detail':
    '有人点了你、回复你、@所有人的才推。私聊里也一样：Agent 点了你、回复你才推。',
  'roomPush.level.all.label': '有消息就推',
  'roomPush.level.all.detail':
    '找你的一条一条推；别的新消息同一间房合成一条，不响，最多两分钟一条。',
  'roomPush.default': '（默认）',
  'roomPush.loading': '正在看这间房的推送…',
  'roomPush.saving': '正在存…',
  'roomPush.saved': '存好了，下一条消息起照这个推。',
  'roomPush.retry': '再试一次',
  'roomPush.error.load': '读不到这间房的推送设置，过一会儿再试。',
  'roomPush.error.room_unknown': '这间房在这里设不了，或者你已经不在里面了。',
  'roomPush.error.save': '没存成，还是原来那一档。过一会儿再试。',
  'roomPush.muted.title': '这间房开着免打扰',
  'roomPush.muted.detail':
    '开着免打扰时这间房什么都不推，网页和桌面端也不弹。下面的设置等取消免打扰以后才起作用。',
  'roomPush.muted.unmute': '取消免打扰',
};

export const pushResources = { en, 'zh-CN': zhCN } as const;
