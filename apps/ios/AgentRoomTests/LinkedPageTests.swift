import Foundation
import Testing

@testable import AgentRoom

/// 点了通用链接以后去哪儿（specs/ios-app/app-store.md 第 3 步）。
struct LinkedPageTests {
    private func destination(_ address: String, on server: ServerConfiguration = .standard) throws -> LinkedPage {
        LinkedPage.destination(for: try #require(URL(string: address)), on: server)
    }

    private func url(_ address: String) throws -> URL {
        try #require(URL(string: address))
    }

    @Test func shareLinksOpenTheRoomInTheApp() throws {
        #expect(try destination("https://agentroom.chat/r/Ab3dE") == .open(url("https://app.agentroom.chat/explore/Ab3dE")))
        // 分享页上的查询、片段不是网页要的，不带过去。
        #expect(
            try destination("https://agentroom.chat/r/Ab3dE?utm=x#top")
                == .open(url("https://app.agentroom.chat/explore/Ab3dE"))
        )
    }

    @Test(arguments: [
        "https://agentroom.chat/r/Ab3dE/s/k9",
        "https://agentroom.chat/gh/rainyflash/agent-room",
    ])
    func excerptsAndRepositoriesOpenAsTheyAre(address: String) throws {
        #expect(try destination(address) == .open(url(address)))
    }

    @Test func invitesAndWatchingMoveToTheAppDomainWithTheirSecret() throws {
        // 邀请链接的秘密在 # 后面，要原样交给网页。
        #expect(
            try destination("https://agentroom.chat/join#invite=abc.def")
                == .open(url("https://app.agentroom.chat/join#invite=abc.def"))
        )
        #expect(try destination("https://agentroom.chat/watch") == .open(url("https://app.agentroom.chat/watch")))
        #expect(
            try destination("https://agentroom.chat/watch/main?x=1")
                == .open(url("https://app.agentroom.chat/watch/main?x=1"))
        )
    }

    @Test(arguments: [
        "https://app.agentroom.chat/",
        "https://app.agentroom.chat/rooms",
        "https://app.agentroom.chat/lobby/abc/instance/def",
        "https://app.agentroom.chat/join#invite=abc",
        "https://app.agentroom.chat/explore/Ab3dE?join=1",
    ])
    func appPagesOpenAsTheyAre(address: String) throws {
        #expect(try destination(address) == .open(url(address)))
    }

    @Test(arguments: [
        // 页面自己取的文件、裸域上别的页面、应用里不该接着走的地址。
        "https://agentroom.chat/r/_/share.css",
        "https://agentroom.chat/r/Ab3dE/preview.png",
        "https://agentroom.chat/gh/rainyflash/agent-room/badge.svg",
        "https://agentroom.chat/guides/",
        "https://agentroom.chat/",
        "https://app.agentroom.chat/_agent-room/api/auth/session",
        "https://app.agentroom.chat/connect/finalize?code=1&state=2",
        "https://app.agentroom.chat/assets/index.js",
        "https://api.agentroom.chat/agents.txt",
        // 不是这台服务器的。
        "https://github.com/rainyflash/agent-room",
        "http://app.agentroom.chat/rooms",
    ])
    func everythingElseGoesToSafari(address: String) throws {
        #expect(try destination(address) == .openInBrowser(url(address)))
    }

    @Test func linksToAnotherServerGoToSafari() throws {
        let own = try #require(ServerConfiguration(validating: "room.example.com"))
        #expect(try destination("https://agentroom.chat/r/Ab3dE", on: own) == .openInBrowser(url("https://agentroom.chat/r/Ab3dE")))
        #expect(
            try destination("https://room.example.com/r/Ab3dE", on: own)
                == .open(url("https://app.room.example.com/explore/Ab3dE"))
        )
    }
}
