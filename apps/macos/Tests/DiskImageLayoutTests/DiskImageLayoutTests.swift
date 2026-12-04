import Foundation
import Testing
@testable import DiskImageLayout

/// The window of Hive.dmg, read back from the bytes `store()` writes with a
/// reader of this file's own (the container and its records) and with
/// Foundation's (the two lists of settings), so what is written is checked
/// by something that did not write it.
@Suite struct DiskImageLayoutTests {
    // MARK: - A reader

    struct Record: Equatable {
        let name: String
        let code: String
        let kind: String
        let value: Data
    }

    struct Read {
        let blocks: [(offset: Int, size: Int)]
        let free: [Int: [Int]]
        let tree: String
        let rootNode: Int
        let levels: Int
        let counted: Int
        let nodes: Int
        let page: Int
        let records: [Record]
    }

    struct Reader {
        let data: Data
        var at: Int

        mutating func u8() -> Int {
            defer { at += 1 }
            return Int(data[data.startIndex + at])
        }

        mutating func u32() -> Int {
            var value = 0
            for _ in 0 ..< 4 { value = value << 8 | u8() }
            return value
        }

        mutating func take(_ count: Int) -> Data {
            defer { at += count }
            return data.subdata(in: data.startIndex + at ..< data.startIndex + at + count)
        }

        mutating func ascii(_ count: Int) -> String { String(decoding: take(count), as: UTF8.self) }
    }

    /// Reads a `.DS_Store` the way Finder's format is laid out: a header
    /// that names the root block, the root block that lists the blocks and
    /// the free ones, the tree's head, and its one node.
    func read(_ store: Data) throws -> Read {
        var header = Reader(data: store, at: 0)
        try #require(header.u32() == 1)
        try #require(header.ascii(4) == "Bud1")
        let rootOffset = header.u32(), rootSize = header.u32()
        try #require(header.u32() == rootOffset, "the header names the root block twice")
        // Offsets count from the fourth byte of the file.
        var root = Reader(data: store, at: 4 + rootOffset)
        let count = root.u32()
        _ = root.u32()
        var addresses: [Int] = []
        for _ in 0 ..< 256 { addresses.append(root.u32()) }
        let blocks = addresses.prefix(count).map { (offset: $0 & ~0x1F, size: 1 << ($0 & 0x1F)) }
        try #require(blocks.first?.offset == rootOffset && blocks.first?.size == rootSize)
        try #require(root.u32() == 1, "one tree")
        let tree = root.ascii(root.u8())
        let headBlock = root.u32()
        var free: [Int: [Int]] = [:]
        for power in 0 ..< 32 {
            let entries = root.u32()
            for _ in 0 ..< entries { free[power, default: []].append(root.u32()) }
        }
        try #require(root.at - (4 + rootOffset) <= rootSize, "the root block holds what was written into it")

        var head = Reader(data: store, at: 4 + blocks[headBlock].offset)
        let rootNode = head.u32(), levels = head.u32(), counted = head.u32(), nodes = head.u32(), page = head.u32()
        var node = Reader(data: store, at: 4 + blocks[rootNode].offset)
        try #require(node.u32() == 0, "a leaf")
        var records: [Record] = []
        for _ in 0 ..< node.u32() {
            let units = node.u32()
            let name = String(decoding: stride(from: 0, to: units, by: 1).map { _ in UInt16(node.u8() << 8 | node.u8()) }, as: UTF16.self)
            let code = node.ascii(4), kind = node.ascii(4)
            let value: Data
            switch kind {
            case "blob": value = node.take(node.u32())
            case "long", "type": value = node.take(4)
            default:
                Issue.record("a record of kind \(kind), which a window's layout does not hold")
                value = Data()
            }
            records.append(Record(name: name, code: code, kind: kind, value: value))
        }
        try #require(node.at - (4 + blocks[rootNode].offset) <= blocks[rootNode].size, "the node fits its block")
        return Read(blocks: blocks, free: free, tree: tree, rootNode: rootNode, levels: levels, counted: counted, nodes: nodes, page: page, records: records)
    }

    func settings(_ read: Read, _ code: String) throws -> [String: Any] {
        let record = try #require(read.records.first { $0.name == "." && $0.code == code })
        let list = try PropertyListSerialization.propertyList(from: record.value, options: [], format: nil)
        return try #require(list as? [String: Any])
    }

    func place(_ read: Read, _ name: String) throws -> (x: Int, y: Int) {
        let record = try #require(read.records.first { $0.name == name && $0.code == "Iloc" })
        try #require(record.value.count == 16)
        var value = Reader(data: record.value, at: 0)
        return (value.u32(), value.u32())
    }

    func hex(_ text: String) -> Data {
        var out = Data()
        var rest = Substring(text)
        while rest.count >= 2 {
            out.append(UInt8(rest.prefix(2), radix: 16)!)
            rest = rest.dropFirst(2)
        }
        return out
    }

    // MARK: - The file

    @Test func theFileIsATreeOfOneNodeInBlocksThatDoNotOverlap() throws {
        let store = try DiskImageLayout.hive(picture: true).store()
        let read = try read(store)
        #expect(read.tree == "DSDB")
        #expect(read.levels == 0)
        #expect(read.nodes == 1)
        #expect(read.page == 4096)
        #expect(read.counted == read.records.count)
        // The file ends where its last block ends.
        let end = try #require(read.blocks.map { $0.offset + $0.size }.max())
        #expect(store.count == 4 + end)
        // A block of 2^n bytes starts at a multiple of 2^n, no two blocks
        // share a byte, and none of them is on a free list. The header is
        // the 32 bytes before the first block.
        var taken: [(Int, Int)] = [(0, 32)]
        for block in read.blocks {
            #expect(block.offset % block.size == 0)
            for (start, size) in taken {
                #expect(block.offset + block.size <= start || start + size <= block.offset, "the block at \(block.offset) lies over the one at \(start)")
            }
            taken.append((block.offset, block.size))
        }
        for (power, offsets) in read.free {
            for offset in offsets {
                #expect(offset % (1 << power) == 0)
                for (start, size) in taken {
                    #expect(offset + (1 << power) <= start || start + size <= offset, "the free block at \(offset) is in use")
                }
            }
        }
        // Used and free blocks together are the whole space a file may take
        // (2 GB), which is how Finder's allocator knows nothing is lost.
        let used = taken.reduce(0) { $0 + $1.1 }
        let unused = read.free.reduce(0) { $0 + $1.value.count * (1 << $1.key) }
        #expect(used + unused == 1 << 31)
    }

    @Test func recordsComeInTheOrderFinderLooksThemUpIn() throws {
        let layout = DiskImageLayout(
            volume: "Hive", background: nil, window: .init(x: 0, y: 0, width: 400, height: 300), iconSize: 64, textSize: 12,
            places: [.init("zebra", x: 1, y: 1), .init("Hive.app", x: 2, y: 2), .init("applications", x: 3, y: 3), .init(".hidden", x: 4, y: 4)]
        )
        let records = try read(try layout.store()).records
        #expect(records.map { "\($0.name) \($0.code)" } == [
            ". bwsp", ". icvl", ". icvp", ". vSrn", ".hidden Iloc", "applications Iloc", "Hive.app Iloc", "zebra Iloc",
        ])
    }

    @Test func theSameLayoutGivesTheSameBytes() throws {
        let layout = DiskImageLayout.hive(picture: true)
        let first = try layout.store()
        for _ in 0 ..< 20 { #expect(try layout.store() == first) }
        #expect(try DiskImageLayout.hive(picture: false).store() != first)
        #expect(try DiskImageLayout.hive(volume: "Hive 2", picture: true).store() != first)
    }

    // MARK: - Hive.dmg's window

    @Test func theAppIsOnTheLeftAndApplicationsOnTheRightOnOneLine() throws {
        let read = try read(try DiskImageLayout.hive(picture: true).store())
        let app = try place(read, "Hive.app"), applications = try place(read, "Applications")
        #expect(app.x < applications.x)
        #expect(app.y == applications.y)
        // The two are placed evenly about the window's middle, with room
        // between them for the arrow: more than an icon's width.
        let width = DiskImageLayout.hivePictureSize.width
        #expect(app.x + applications.x == width)
        #expect(applications.x - app.x >= 2 * 128)
        // An icon and the name under it stay inside the window.
        #expect(app.x - 64 >= 40 && applications.x + 64 <= width - 40)
    }

    @Test func theWindowIsThePicturesSizeAndCarriesNoBars() throws {
        let read = try read(try DiskImageLayout.hive(picture: true).store())
        let window = try settings(read, "bwsp")
        let size = DiskImageLayout.hivePictureSize
        #expect(window["WindowBounds"] as? String == "{{300, 280}, {\(size.width), \(size.height)}}")
        for bar in ["ShowSidebar", "ShowToolbar", "ShowStatusBar", "ShowPathbar", "ShowTabView", "ContainerShowSidebar", "PreviewPaneVisibility"] {
            #expect(window[bar] as? Bool == false, "\(bar)")
        }
        let view = try #require(read.records.first { $0.code == "icvl" })
        #expect(view.value == Data("icnv".utf8), "the window opens in icon view")
    }

    @Test func iconsStayWhereTheyArePutOverThePicture() throws {
        let read = try read(try DiskImageLayout.hive(picture: true).store())
        let icons = try settings(read, "icvp")
        #expect(icons["arrangeBy"] as? String == "none")
        #expect(icons["iconSize"] as? Double == 128)
        #expect(icons["textSize"] as? Double == 13)
        #expect(icons["labelOnBottom"] as? Bool == true)
        #expect(icons["backgroundType"] as? Int == 2, "2 is a picture")
        #expect(icons["backgroundImageAlias"] as? Data == DiskImageLayout.alias(volume: "Hive", file: ".background.tiff"))
        #expect(icons.count == 17)
    }

    @Test func withoutAPictureTheIconsKeepTheirPlacesOnFindersBackground() throws {
        let read = try read(try DiskImageLayout.hive(picture: false).store())
        let icons = try settings(read, "icvp")
        #expect(icons["backgroundType"] as? Int == 0)
        #expect(icons["backgroundImageAlias"] == nil)
        #expect(try place(read, "Hive.app") == (DiskImageLayout.hiveApp.x, DiskImageLayout.hiveApp.y))
        #expect(try place(read, "Applications") == (DiskImageLayout.hiveApplications.x, DiskImageLayout.hiveApplications.y))
        #expect(!read.records.contains { $0.name == DiskImageLayout.hivePicture })
    }

    /// A Finder set to show hidden files shows the layout's own two files
    /// as icons. They get places under the window's lower edge.
    @Test func theLayoutsOwnFilesArePlacedBelowTheWindow() throws {
        let read = try read(try DiskImageLayout.hive(picture: true).store())
        for name in [".DS_Store", ".background.tiff"] {
            let at = try place(read, name)
            #expect(at.y - 64 > DiskImageLayout.hivePictureSize.height, "\(name) at y \(at.y) would show in the window")
        }
    }

    // MARK: - The picture

    /// The picture is drawn by scripts/brand.py, which holds the two icons'
    /// places a second time and writes them into the SVG. An arrow drawn
    /// for other places than Finder is given points at nothing.
    @Test func thePictureIsDrawnForThePlacesFinderIsGiven() throws {
        let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../Resources/DiskImage.svg").standardizedFileURL
        let svg = try String(contentsOf: file, encoding: .utf8)
        let size = DiskImageLayout.hivePictureSize
        #expect(svg.contains("viewBox=\"0 0 \(size.width) \(size.height)\""), "the picture is \(size.width) by \(size.height) points")
        let app = DiskImageLayout.hiveApp, applications = DiskImageLayout.hiveApplications
        #expect(
            svg.contains("places: \(app.name) \(app.x) \(app.y), \(applications.name) \(applications.x) \(applications.y) -->"),
            "scripts/brand.py (DMG_APP, DMG_APPLICATIONS) and DiskImageLayout.swift name different places"
        )
        // The arrow lies between the two icons, on their line.
        let arrow = try #require(svg.range(of: "<linearGradient id=\"arrow\""))
        let tag = String(svg[arrow.lowerBound...].prefix { $0 != ">" })
        func number(_ name: String) throws -> Double {
            let start = try #require(tag.range(of: " \(name)=\""))
            return try #require(Double(tag[start.upperBound...].prefix { $0 != "\"" }))
        }
        let tail = try number("x1"), tip = try number("x2")
        #expect(try number("y1") == Double(app.y))
        #expect(Double(app.x + 64) < tail && tail < tip && tip < Double(applications.x - 64), "the arrow runs from \(tail) to \(tip)")
        // build.sh draws the picture with sips. Where a line took its
        // colour from its group and named an opacity of its own, sips drew
        // it at full strength (rsvg-convert did not), so the picture names
        // no opacity at all, and nothing else the app's icon does not use.
        for word in ["opacity", "<mask", "<filter", "<text", "<image"] {
            #expect(!svg.contains(word), "\(word) in the picture: build.sh's sips may not draw it as other renderers do")
        }
    }

    // MARK: - The record that points at the picture

    /// The bytes of the record that made Finder (macOS 27.0.1) draw the
    /// picture of an image built without being mounted, as the mac_alias
    /// library wrote them for `.background.png` on a volume named Hive.
    @Test func theAliasIsTheOneFinderFollowed() {
        let followed = hex(
            "00000000012a000200000448697665000000000000000000000000000000000000000000000000000000482b0000000000020f2e6261636b67726f756e64"
                + "2e706e6700000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000"
                + "000000000000ffffffff00000000000000000000000000000000000000044869766500100008000000000000000000110008000000000000000000020014"
                + "486976653a2e6261636b67726f756e642e706e67000e0020000f002e006200610063006b00670072006f0075006e0064002e0070006e0067000f000a0004"
                + "0048006900760065001200102f2e6261636b67726f756e642e706e670013000d2f566f6c756d65732f4869766500ffff0000"
        )
        #expect(followed.count == 298)
        #expect(DiskImageLayout.alias(volume: "Hive", file: ".background.png") == followed)
    }

    @Test func theAliasNamesTheVolumeTheRootFolderAndTheFile() throws {
        let alias = DiskImageLayout.alias(volume: "Hive", file: ".background.tiff")
        var fixed = Reader(data: alias, at: 0)
        #expect(fixed.u32() == 0)
        #expect(fixed.u8() << 8 | fixed.u8() == alias.count, "the record says how long it is")
        #expect(fixed.u8() << 8 | fixed.u8() == 2, "version 2")
        #expect(alias.count % 2 == 0)
        // Folder 2 is the root of every volume.
        var folder = Reader(data: alias, at: 6 + 2 + 2 + 28 + 4 + 2 + 2)
        #expect(folder.u32() == 2)
        // The tags after the fixed 150 bytes, up to the one that ends them.
        var tags: [Int: Data] = [:]
        var tag = Reader(data: alias, at: 150)
        while true {
            let id = tag.u8() << 8 | tag.u8(), length = tag.u8() << 8 | tag.u8()
            if id == 0xFFFF { break }
            tags[id] = tag.take(length)
            if length % 2 == 1 { _ = tag.u8() }
        }
        #expect(tag.at == alias.count, "nothing follows the end")
        #expect(tags[18] == Data("/.background.tiff".utf8), "the path on the volume")
        #expect(tags[19] == Data("/Volumes/Hive".utf8), "where the volume is mounted")
        #expect(tags[2] == Data("Hive:.background.tiff".utf8))
        #expect(tags[0] == Data("Hive".utf8))
    }

    // MARK: - A list of settings

    @Test func settingsAreWrittenAsAListFoundationReads() throws {
        let long = String(repeating: "x", count: 40)
        let data = Data((0 ..< 300).map { UInt8($0 % 251) })
        let written = DiskImageLayout.plist([
            ("b", .flag(true)), ("a", .flag(false)), ("whole", .whole(180)), ("large", .whole(70000)), ("real", .real(13.5)),
            ("text", .text("none")), ("long", .text(long)), ("bytes", .bytes(data)), ("short", .bytes(Data([1, 2, 3]))),
        ])
        var format = PropertyListSerialization.PropertyListFormat.xml
        let list = try #require(try PropertyListSerialization.propertyList(from: written, options: [], format: &format) as? [String: Any])
        #expect(format == .binary)
        #expect(list.count == 9)
        #expect(list["a"] as? Bool == false)
        #expect(list["b"] as? Bool == true)
        #expect(list["whole"] as? Int == 180)
        #expect(list["large"] as? Int == 70000)
        #expect(list["real"] as? Double == 13.5)
        #expect(list["text"] as? String == "none")
        #expect(list["long"] as? String == long)
        #expect(list["bytes"] as? Data == data)
        #expect(list["short"] as? Data == Data([1, 2, 3]))
        // The order the settings are given in does not reach the bytes.
        #expect(DiskImageLayout.plist([("b", .whole(2)), ("a", .whole(1))]) == DiskImageLayout.plist([("a", .whole(1)), ("b", .whole(2))]))
    }

    // MARK: - What cannot be written

    @Test func aLayoutThatCannotBeWrittenSaysWhy() {
        func error(_ change: (inout DiskImageLayout) -> Void) -> DiskImageLayoutError? {
            var layout = DiskImageLayout.hive(picture: true)
            change(&layout)
            do {
                _ = try layout.store()
                return nil
            } catch {
                return error as? DiskImageLayoutError
            }
        }
        #expect(error { _ in } == nil)
        #expect(error { $0.volume = "" } == .volume(""))
        #expect(error { $0.volume = "Hive: the app" } == .volume("Hive: the app"))
        #expect(error { $0.volume = "Häuschen" } == .volume("Häuschen"))
        #expect(error { $0.volume = String(repeating: "h", count: 28) } == .volume(String(repeating: "h", count: 28)))
        #expect(error { $0.volume = String(repeating: "h", count: 27) } == nil)
        #expect(error { $0.background = ".background/picture.tiff" } == .picture(".background/picture.tiff"))
        #expect(error { $0.places.append(.init("hive.APP", x: 1, y: 1)) } == .placedTwice("hive.APP"))
        #expect(error { $0.places.append(.init("", x: 1, y: 1)) } == .place(""))
        #expect(error { $0.places.append(.init("there", x: -1, y: 1)) } == .place("there"))
        #expect(error { $0.window = .init(x: 0, y: 0, width: 0, height: 400) } == .window)
        #expect(error { $0.iconSize = 8 } == .iconSize(8))
        #expect(error { $0.textSize = 40 } == .textSize(40))
        // Hundreds of places do not fit the file's one page; the error says so.
        let many = error { layout in
            for index in 0 ..< 200 { layout.places.append(.init("file-\(index)", x: index, y: index)) }
        }
        guard case .tooLarge = many else {
            Issue.record("200 places gave \(String(describing: many))")
            return
        }
        #expect(many?.description.contains("one page of the file holds 4096") == true)
    }

    // MARK: - The folder the image is made from

    /// A folder as build.sh stages it: the app, the link to Applications
    /// and, when asked, the picture.
    func stage(picture: Bool, applications: Bool = true) throws -> URL {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("hive-dmg-stage-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder.appendingPathComponent("Hive.app/Contents"), withIntermediateDirectories: true)
        if applications {
            // It points at nothing here, as it may where an image is built.
            try FileManager.default.createSymbolicLink(atPath: folder.appendingPathComponent("Applications").path, withDestinationPath: "/no/such/folder")
        }
        if picture { try Data("a picture".utf8).write(to: folder.appendingPathComponent(DiskImageLayout.hivePicture)) }
        return folder
    }

    func problem(_ work: () throws -> String) -> String? {
        do {
            _ = try work()
            return nil
        } catch {
            return (error as? DiskImageFolderProblem)?.description ?? "another error: \(error)"
        }
    }

    @Test func aFolderIsLaidOutOverItsPictureAndThenPassesTheCheck() throws {
        let folder = try stage(picture: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        // Nothing is laid out yet, and the check says so.
        #expect(problem { try DiskImageLayout.checkHive(in: folder) } == "\(folder.path) holds no .DS_Store, so Finder would lay the window out by itself")
        let said = try DiskImageLayout.layOutHive(in: folder, needPicture: true)
        #expect(said == "Hive.app at 180,168 and Applications at 480,168 in a window of 660 by 400, over .background.tiff")
        #expect(try Data(contentsOf: folder.appendingPathComponent(".DS_Store")) == DiskImageLayout.hive(picture: true).store())
        #expect(try DiskImageLayout.checkHive(in: folder, needPicture: true) == said)
    }

    @Test func aFolderWithoutThePictureKeepsItsIconsInPlaceAndIsRefusedWhereThePictureIsNeeded() throws {
        let folder = try stage(picture: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        #expect(problem { try DiskImageLayout.layOutHive(in: folder, needPicture: true) } == "\(folder.path) holds no .background.tiff, so the window would open without its picture")
        #expect(!FileManager.default.fileExists(atPath: folder.appendingPathComponent(".DS_Store").path), "a refused folder is left as it was")
        let said = try DiskImageLayout.layOutHive(in: folder)
        #expect(said.hasSuffix("on Finder's own background (no .background.tiff in the folder)"))
        #expect(try Data(contentsOf: folder.appendingPathComponent(".DS_Store")) == DiskImageLayout.hive(picture: false).store())
        #expect(try DiskImageLayout.checkHive(in: folder) == said)
        // This is what a release asks, and it is told no.
        #expect(problem { try DiskImageLayout.checkHive(in: folder, needPicture: true) } == "\(folder.path) holds no .background.tiff, so the window would open without its picture")
    }

    @Test func theCheckRefusesALayoutThatIsNotThisFoldersOwn() throws {
        let folder = try stage(picture: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        _ = try DiskImageLayout.layOutHive(in: folder)
        // Laid out for a volume of another name: Finder would not find the picture.
        let other = problem { try DiskImageLayout.checkHive(in: folder, volume: "Hive Beta") }
        #expect(other?.contains("is not the layout of a volume named Hive Beta over .background.tiff") == true, "\(other ?? "passed")")
        // The picture went missing after the layout was written: the layout points at nothing.
        try FileManager.default.removeItem(at: folder.appendingPathComponent(DiskImageLayout.hivePicture))
        let gone = problem { try DiskImageLayout.checkHive(in: folder) }
        #expect(gone?.contains("is not the layout of a volume named Hive without a picture") == true, "\(gone ?? "passed")")
        // A file Finder wrote, or anything else that is not the layout.
        try Data("Bud1, but not ours".utf8).write(to: folder.appendingPathComponent(".DS_Store"))
        let foreign = problem { try DiskImageLayout.checkHive(in: folder) }
        #expect(foreign?.contains("(18 bytes there, 8196 expected)") == true, "\(foreign ?? "passed")")
    }

    @Test func aFolderThatLacksWhatTheWindowShowsIsNotLaidOut() throws {
        let folder = try stage(picture: true, applications: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        #expect(problem { try DiskImageLayout.layOutHive(in: folder) } == "\(folder.path) holds no Applications, which the window shows")
        #expect(!FileManager.default.fileExists(atPath: folder.appendingPathComponent(".DS_Store").path))
        try FileManager.default.removeItem(at: folder.appendingPathComponent("Hive.app"))
        #expect(problem { try DiskImageLayout.layOutHive(in: folder) } == "\(folder.path) holds no Hive.app, which the window shows")
    }

    // MARK: - On a disk image

    /// `hdiutil create -srcfolder` is how build.sh makes the image: the
    /// layout and the picture must come out of it as they went in, hidden
    /// names and all, with nothing to see beside the app and Applications.
    @Test func theLayoutSurvivesBeingMadeIntoADiskImage() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("hive-dmg-layout-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let stage = root.appendingPathComponent("stage"), mount = root.appendingPathComponent("mount")
        try FileManager.default.createDirectory(at: stage.appendingPathComponent("Hive.app/Contents"), withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: mount, withIntermediateDirectories: true)
        try Data("an app, as far as this test goes".utf8).write(to: stage.appendingPathComponent("Hive.app/Contents/Info.plist"))
        try FileManager.default.createSymbolicLink(atPath: stage.appendingPathComponent("Applications").path, withDestinationPath: "/Applications")
        let picture = Data("a picture, as far as this test goes".utf8)
        try picture.write(to: stage.appendingPathComponent(DiskImageLayout.hivePicture))
        let store = try DiskImageLayout.hive(picture: true).store()
        try store.write(to: stage.appendingPathComponent(DiskImageLayout.storeName))

        let image = root.appendingPathComponent("Hive.dmg")
        let made = run("/usr/bin/hdiutil", ["create", "-volname", "Hive", "-srcfolder", stage.path, "-ov", "-format", "UDZO", image.path])
        try #require(made.status == 0, "hdiutil create: \(made.output)")
        let attached = run("/usr/bin/hdiutil", ["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint", mount.path, image.path])
        try #require(attached.status == 0, "hdiutil attach: \(attached.output)")
        defer {
            if run("/usr/bin/hdiutil", ["detach", mount.path]).status != 0 { _ = run("/usr/bin/hdiutil", ["detach", "-force", mount.path]) }
        }
        #expect(try Data(contentsOf: mount.appendingPathComponent(DiskImageLayout.storeName)) == store)
        #expect(try Data(contentsOf: mount.appendingPathComponent(DiskImageLayout.hivePicture)) == picture)
        // What the window shows is the app and Applications; the two files
        // that lay it out are there and hidden. macOS may add hidden folders
        // of its own to a volume (.fseventsd), which no window shows.
        let held = try FileManager.default.contentsOfDirectory(atPath: mount.path)
        #expect(held.filter { !$0.hasPrefix(".") }.sorted() == ["Applications", "Hive.app"])
        #expect(held.contains(".DS_Store") && held.contains(".background.tiff"))
    }

    func run(_ program: String, _ arguments: [String]) -> (status: Int32, output: String) {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: program)
        process.arguments = arguments
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = pipe
        do {
            try process.run()
        } catch {
            return (-1, "\(error)")
        }
        let output = pipe.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        return (process.terminationStatus, String(decoding: output, as: UTF8.self))
    }
}
