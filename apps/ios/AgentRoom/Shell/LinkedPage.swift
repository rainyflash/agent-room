import Foundation

/// 点了通用链接（specs/ios-app/app-store.md 第 3 步）以后去哪儿。只看地址，不碰 WebKit，单元测试直接测它。
///
/// 系统交过来的是 `tools/prodops/render.py` 的 apple-app-site-association 里写的那几种地址，
/// 这里照样只认那几种：裸域的分享页、一段对话、仓库地址、邀请链接、围观页，网页域名上网页应用自己的页面。
enum LinkedPage: Equatable {
    /// 在应用的网页里打开。
    case open(URL)
    /// 不是这台服务器的（换了别的服务器），或者应用里没有对应的页面：在应用里的 Safari 页里打开。
    case openInBrowser(URL)

    static func destination(for url: URL, on server: ServerConfiguration) -> LinkedPage {
        guard server.owns(url), let host = url.host?.lowercased(),
              let components = URLComponents(url: url, resolvingAgainstBaseURL: false)
        else { return .openInBrowser(url) }
        let segments = components.percentEncodedPath.split(separator: "/", omittingEmptySubsequences: false).dropFirst()
        if host == "app.\(server.domain)" {
            return appPage(url, segments: Array(segments))
        }
        if host == server.domain {
            return barePage(url, components: components, segments: Array(segments), on: server)
        }
        return .openInBrowser(url)
    }

    /// 网页域名：网页应用自己的页面原样打开（邀请链接的秘密在 `#` 后面，跟着一起交给网页）。
    /// 连接页、登录回调、接口和打包文件不在网页里接着走。
    private static func appPage(_ url: URL, segments: [Substring]) -> LinkedPage {
        let first = segments.first?.lowercased() ?? ""
        let blocked: Set<String> = ["_agent-room", "assets", "auth", "connect"]
        return blocked.contains(first) ? .openInBrowser(url) : .open(url)
    }

    /// 裸域：分享页换成网页里这间房的详情；一段对话、仓库地址是控制面出的页面，在网页里原样打开；
    /// 邀请链接和围观页照 Caddy 的跳转换到网页域名。
    private static func barePage(
        _ url: URL,
        components: URLComponents,
        segments: [Substring],
        on server: ServerConfiguration
    ) -> LinkedPage {
        let named = segments.allSatisfy { !$0.isEmpty }
        switch (segments.first.map(String.init) ?? "", segments.count) {
        case ("r", 2) where named && segments[1] != "_":
            return .open(onApp(server, path: "/explore/\(segments[1])", query: nil, fragment: nil) ?? url)
        case ("r", 4) where named && segments[1] != "_" && segments[2] == "s":
            return .open(url)
        case ("gh", 3) where named:
            return .open(url)
        case ("join", 1), ("watch", 1), ("watch", 2):
            let moved = onApp(
                server,
                path: components.percentEncodedPath,
                query: components.percentEncodedQuery,
                fragment: components.percentEncodedFragment
            )
            return moved.map(LinkedPage.open) ?? .openInBrowser(url)
        default:
            return .openInBrowser(url)
        }
    }

    private static func onApp(
        _ server: ServerConfiguration,
        path: String,
        query: String?,
        fragment: String?
    ) -> URL? {
        guard var components = URLComponents(url: server.appURL, resolvingAgainstBaseURL: false) else { return nil }
        components.percentEncodedPath = path
        components.percentEncodedQuery = query
        components.percentEncodedFragment = fragment
        return components.url
    }
}
