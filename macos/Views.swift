import SwiftUI
import AppKit

extension View {
    func glass() -> some View {
        let shape = RoundedRectangle(cornerRadius: 21, style: .continuous)
        return self.background(.ultraThinMaterial, in: shape)
            .overlay(shape.stroke(LinearGradient(colors: [.white.opacity(0.62),.white.opacity(0.12),.white.opacity(0.35)],
                                                startPoint: .topLeading, endPoint: .bottomTrailing), lineWidth: 1))
            .shadow(color: .black.opacity(0.16), radius: 12, y: 5)
    }
}

struct Picture: View {
    let wall: Wall
    let size: Int
    @State private var image: NSImage?
    var body: some View {
        GeometryReader { geo in
            if let image {
                Image(nsImage: image).resizable().scaledToFill()
                    .frame(width: geo.size.width, height: geo.size.height).clipped()
            } else { Color.indigo.opacity(0.2) }
        }
        .task(id: wall.path) {
            let item = wall, limit = size
            let bitmap = await Library.image(item, maxPixels: limit)
            if !Task.isCancelled { image = bitmap.map { NSImage(cgImage: $0, size: .zero) } }
        }
    }
}

private struct UpdateBadge: View {
    @ObservedObject var updates: Updates

    var body: some View {
        if updates.available {
            Text("有更新").font(.system(size: 12, weight: .semibold))
                .foregroundStyle(.black).padding(.horizontal, 8).padding(.vertical, 3)
                .background(.mint, in: Capsule())
        }
    }
}

struct MainView: View {
    @ObservedObject var desk: Desk
    @State private var groupName = ""
    @State private var full = false
    @State private var libraryHeight: CGFloat = 266
    var library: Bool { desk.page == .walls || desk.page == .stars }
    var body: some View {
        ZStack {
            LinearGradient(colors: [Color(red: 0.12, green: 0.19, blue: 0.38),.indigo, .black],
                           startPoint: .topLeading, endPoint: .bottomTrailing)
            if let wall = desk.current {
                if library && wall.dynamic && desk.managerVisible {
                    PreviewPlayer(url: wall.url, paused: desk.automaticPause != nil || (desk.paused && wall.id == desk.applied), fps: desk.previewRate).id(wall.path)
                } else {
                    Picture(wall: wall, size: library ? 3840 : 1440).id(wall.path + String(library)).blur(radius: library ? 0 : 20)
                }
            }
            if full {
                VStack {
                    HStack {
                        Spacer()
                        Button { full = false } label: { Image(systemName: "arrow.down.right.and.arrow.up.left").padding(12).glass() }
                            .buttonStyle(.plain).keyboardShortcut(.cancelAction)
                    }
                    Spacer()
                }.padding(36)
            } else {
                LinearGradient(colors: [.black.opacity(0.37),.clear,.black.opacity(0.45)], startPoint: .top, endPoint: .bottom)
                if !library { Color.black.opacity(0.28) }
                HStack(spacing: 22) {
                    sidebar.frame(width: 196)
                    VStack(spacing: 18) {
                        topBar
                        switch desk.page {
                        case .walls, .stars: browser
                        case .groups, .cards: cards
                        case .studio: StudioView(desk: desk)
                        case .settings: SettingsView(desk: desk, updates: desk.updates)
                        }
                    }
                }.padding(20).padding(.top, 16)
            }
        }.ignoresSafeArea().frame(minWidth: 920, minHeight: 625)
        .preferredColorScheme(.dark).tint(.indigo)
        .sheet(item: $desk.detail) { WallDetails(desk: desk, wall: $0) }
        .sheet(isPresented: $desk.welcome) { WelcomeView(desk: desk) }
        .alert("StarDesk", isPresented: Binding(get: { !desk.alert.isEmpty }, set: { if !$0 { desk.alert = "" } })) {
            Button("好") { desk.alert = "" }
        } message: { Text(desk.alert) }
    }
    var sidebar: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 44, height: 44)
                Text("StarDesk").font(.system(size: 22, weight: .bold, design: .rounded))
            }.padding(.vertical, 20).padding(.leading, 4)
            ForEach(Page.allCases, id: \.self) { entry in
                if entry == .stars {
                    Divider().padding(.vertical, 12)
                    Text("我的空间").font(.caption.bold()).foregroundStyle(.secondary).padding(.leading, 16)
                }
                if entry == .settings { Spacer(); Divider() }
                Button {
                    desk.page = entry
                    desk.query = ""
                    if entry == .groups { desk.scan() }
                } label: {
                    HStack {
                        Label(entry.rawValue, systemImage: entry.symbol)
                        Spacer()
                        if entry == .stars { Text("\(desk.favorites.count)").foregroundStyle(.secondary) }
                        if entry == .settings { UpdateBadge(updates: desk.updates) }
                    }
                    .font(.system(size: 15, weight: desk.page == entry ? .semibold : .regular))
                    .padding(14).background(.white.opacity(desk.page == entry ? 0.18 : 0), in: RoundedRectangle(cornerRadius: 14))
                    .contentShape(Rectangle())
                }.buttonStyle(.plain)
            }
        }.padding(12).glass()
    }
    var topBar: some View {
        HStack(spacing: 12) {
            Text(desk.page.rawValue).font(.system(size: 25, weight: .bold))
            Spacer()
            if library {
                if !desk.importing.isEmpty || desk.fetchingDefaults {
                    Button(desk.fetchingDefaults ? desk.downloadNotice : desk.importing) { desk.tab = 6; desk.page = .studio }
                        .lineLimit(1).buttonStyle(.plain).font(.caption)
                }
                HStack {
                    Image(systemName: "magnifyingglass")
                    TextField("搜索壁纸", text: $desk.query).textFieldStyle(.plain).frame(width: 170)
                }.padding(11).glass()
                Button(action: desk.addWall) { Label(desk.busy ? "正在导入…" : "导入壁纸", systemImage: "plus") }
                    .buttonStyle(.borderedProminent).disabled(desk.busy).keyboardShortcut("o").controlSize(.large)
            } else if desk.page == .cards {
                Button("撤销布局", action: desk.undoLayout).disabled(desk.studio.history.isEmpty)
                Button(desk.editing ? "完成编辑" : "编辑桌面") { desk.editing.toggle() }
                Button(desk.hidden ? "显示全部" : "隐藏全部", action: desk.toggleHidden)
            } else if desk.page == .groups {
                TextField("新分组名称", text: $groupName).frame(width: 120)
                Button("新建分组") { desk.createGroup(groupName); groupName = "" }.disabled(groupName.isEmpty)
                Button("重新扫描") { desk.scan() }.disabled(desk.scanning)
                Button("手动添加", action: desk.addIcons).buttonStyle(.borderedProminent)
            }
        }.frame(height: 42)
    }
    var browser: some View {
        GeometryReader { geo in
            let matching = desk.matching
            VStack(spacing: 18) {
                Spacer(minLength: 0)
                if let wall = desk.current {
                    hero(wall)
                } else {
                    Button("选择 Wallpapers 文件夹", action: desk.chooseLibrary)
                    Spacer()
                }
                VStack(spacing: 14) {
                    HStack {
                        Text("我的壁纸").font(.title3.bold())
                        Text("\(matching.count)").foregroundStyle(.secondary)
                        Spacer()
                        Picker("排序", selection: $desk.studio.order) {
                            ForEach(WallSort.allCases, id: \.self) { Text($0.rawValue) }
                        }.labelsHidden().frame(width: 110)
                        Picker("分类", selection: $desk.filter) {
                            ForEach(["全部","动态","静态","本地导入"], id: \.self) { Text($0) }
                        }.labelsHidden().pickerStyle(.segmented).frame(maxWidth: 270)
                        Button { libraryHeight = libraryHeight > 266 ? 266 : 10000 } label: {
                            Image(systemName: "square.grid.2x2")
                        }.help("展开或收起壁纸库")
                        Button(action: desk.reload) { Image(systemName: "arrow.clockwise") }.help("重新读取壁纸")
                    }
                    ScrollView {
                        if desk.walls.isEmpty {
                            if desk.fetchingDefaults { ProgressView("正在下载默认壁纸…").padding(30) }
                            else { Button("下载默认壁纸", action: desk.fetchDefaults).padding(30) }
                        } else if matching.isEmpty { Text("没有符合条件的壁纸").foregroundStyle(.secondary).padding(30) }
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 152, maximum: 288),spacing: 14)], spacing: 18) {
                            ForEach(matching) { wall in tile(wall) }
                        }.padding(2)
                    }
                }.padding(18).frame(height: min(geo.size.height - 108, libraryHeight)).glass()
            }.frame(height: geo.size.height)
        }
    }
    func hero(_ wall: Wall) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 7) {
                HStack {
                    Circle().fill(Color.mint).frame(width: 7, height: 7)
                    Text(wall.id == desk.applied ? (desk.paused ? "已暂停" : desk.automaticPause ?? "正在使用") : "预览中")
                    Text("·")
                    Text(wall.imported ? "本地导入" : "默认壁纸")
                }
                Text(wall.title).font(.system(size: 32, weight: .bold)).lineLimit(1)
            }.shadow(color: .black, radius: 4, y: 1)
            Spacer()
            HStack(spacing: 14) {
                if desk.applied != wall.id {
                    Button("应用到桌面") { desk.apply(wall) }.buttonStyle(.borderedProminent).controlSize(.large)
                } else {
                    if wall.dynamic {
                        Button(action: desk.pause) { Image(systemName: desk.paused ? "play" : "pause") }
                        Button { desk.muted.toggle() } label: { Image(systemName: desk.muted ? "speaker.slash" : "speaker.wave.2") }
                    }
                    Button(action: desk.restore) { Image(systemName: "arrow.uturn.backward") }.help("恢复原桌面")
                }
                Button { desk.detail = wall } label: { Image(systemName: "info.circle") }.help("详情与标签")
                heart(wall)
                Button { full = true } label: { Image(systemName: "arrow.up.left.and.arrow.down.right") }
            }.buttonStyle(.plain).font(.title3).padding(10).glass()
        }.padding(.horizontal, 5)
    }
    func heart(_ wall: Wall) -> some View {
        let favorite = desk.favorites.contains(wall.id)
        return Button { desk.star(wall) } label: {
            Image(systemName: favorite ? "heart.fill" : "heart").foregroundColor(favorite ? .pink : .white)
        }.buttonStyle(.plain)
    }
    func tile(_ wall: Wall) -> some View {
        VStack {
            Button { desk.selected = wall.id } label: {
                WallThumbnail(wall: wall, hoverEnabled: desk.studio.hover && desk.automaticPause == nil && desk.managerVisible).aspectRatio(1.58, contentMode: .fit)
                    .clipShape(RoundedRectangle(cornerRadius: 14))
                    .overlay(RoundedRectangle(cornerRadius: 14).stroke(.white.opacity(wall.id == desk.current?.id ? 0.95 : 0.16), lineWidth: 2))
                    .overlay(alignment: .topLeading) {
                        if wall.dynamic { Text("动态").font(.caption).padding(6).background(.black.opacity(0.5), in: Capsule()).padding(7) }
                    }
            }.buttonStyle(.plain)
            HStack { Text(wall.title).lineLimit(1); Spacer(); heart(wall) }
        }
        .contextMenu {
            Button("应用到桌面") { desk.apply(wall) }
            Button(desk.favorites.contains(wall.id) ? "取消收藏" : "收藏") { desk.star(wall) }
            Button("壁纸详情与标签") { desk.detail = wall }
            Button(desk.studio.playlist.items.contains(wall.id) ? "移出播放列表" : "加入播放列表") { desk.queue(wall.id) }
            Button("在访达中显示") { NSWorkspace.shared.activateFileViewerSelecting([wall.url]) }
            Divider()
            Button("移到废纸篓", role: .destructive) { desk.remove(wall) }
        }
    }
    var cards: some View {
        let keys = desk.page == .cards ? GlassCard.types : desk.groups.keys.sorted().map { "group:" + $0 }
        return ScrollView {
            if keys.isEmpty { Text(desk.scanning ? "正在读取桌面…" : "可以手动添加应用、文件或文件夹").padding(48) }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 295), spacing: 16)], spacing: 16) {
                ForEach(keys, id: \.self) { key in
                    GlassCard(desk: desk, key: key, desktop: false).frame(height: 290)
                }
            }.padding(2)
        }
    }
}

struct SettingsView: View {
    @ObservedObject var desk: Desk
    @ObservedObject var updates: Updates
    @AppStorage("automaticUpdates") var automatic = true
    @AppStorage("autoInstallUpdates") var autoInstall = true
    @AppStorage("exitBehavior") var exitBehavior = ExitBehavior.ask
    @AppStorage("downloadSource") var source = "自动"
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                Text("壁纸与桌面").font(.title2.bold())
                Toggle("登录时打开 StarDesk", isOn: Binding(get: { desk.login }, set: desk.setLogin))
                Toggle("桌面壁纸静音", isOn: $desk.muted)
                Picker("退出时的壁纸引擎", selection: $exitBehavior) {
                    ForEach(ExitBehavior.allCases, id: \.self) { Text($0.title).tag($0) }
                }.pickerStyle(.segmented).frame(maxWidth: 460)
                HStack {
                    Button("恢复原桌面", action: desk.restore)
                    Button(desk.hidden ? "恢复所有组件" : "隐藏所有组件", action: desk.toggleHidden)
                }
                Divider().padding(.vertical, 6)
                Text("壁纸文件").font(.title2.bold())
                Text("删除 Default 中的文件后，刷新壁纸库即可。导入的副本单独存放在 Imports 中。")
                HStack {
                    Button("补齐默认壁纸", action: desk.fetchDefaults).disabled(desk.fetchingDefaults)
                    Text(desk.downloadNotice).foregroundStyle(.secondary)
                }
                Text(Library.writable.path).textSelection(.enabled).foregroundStyle(.secondary)
                HStack {
                    Button("打开默认壁纸目录") { NSWorkspace.shared.open(Library.root.appendingPathComponent("Default")) }
                    Button("打开导入目录") { NSWorkspace.shared.open(Library.writable) }
                    Button("选择壁纸目录…", action: desk.chooseLibrary)
                }
                Divider().padding(.vertical, 6)
                Text("软件更新").font(.title2.bold())
                Toggle("启动时自动检查更新", isOn: $automatic)
                    .onChange(of: automatic) { if !$0 { autoInstall = false } }
                Toggle("自动下载、安装更新并重启 StarDesk", isOn: $autoInstall)
                    .onChange(of: autoInstall) { enabled in
                        if enabled {
                            automatic = true
                            if updates.available { updates.download(installer: true, install: true, automatic: true) }
                        }
                    }
                Text("更新位置  " + Bundle.main.bundlePath).textSelection(.enabled).foregroundStyle(.secondary)
                Picker("下载线路", selection: $source) {
                    ForEach(["自动","中国大陆","GitHub"], id: \.self) { Text($0) }
                }.frame(width: 240)
                .help("中国大陆优先使用 CNB，失败时切换到 GitHub 镜像。其他地区直连 GitHub。")
                Text(updates.message).foregroundStyle(.secondary)
                HStack {
                    Button("检查更新", action: updates.check)
                    if updates.available {
                        Button("下载并安装") { updates.download(installer: true, install: true) }
                        Button("下载安装包") { updates.download(installer: true) }
                        Button("下载通用便携版") { updates.download(installer: false) }
                    }
                    Spacer()
                    Button("退出 StarDesk") { NSApp.terminate(nil) }
                }.disabled(updates.busy)
            }.toggleStyle(.switch).padding(26).glass().padding(8)
        }
    }
}
