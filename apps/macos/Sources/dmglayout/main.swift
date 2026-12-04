// dmglayout: lays out the window Finder opens for Hive.dmg.
//
//   dmglayout FOLDER                  write FOLDER/.DS_Store: Hive.app on the left,
//                                     Applications on the right, and behind them
//                                     FOLDER/.background.tiff when it is there
//   dmglayout --check FOLDER          say whether FOLDER (the folder an image is made
//                                     from, or the image mounted) carries exactly that
//   dmglayout --picture-size          print the picture's width and height in points
//   dmglayout --picture-name          print the picture's file name (.background.tiff)
//
//   --volume NAME     the volume's name (default Hive); Finder finds the picture by it
//   --need-picture    fail when FOLDER holds no .background.tiff
//
// apps/macos/scripts/build.sh --dmg runs it on the folder it makes the image
// from; apps/macos/scripts/release.sh checks the image it hands over. What it
// writes and checks is DiskImageLayout's (Sources/DiskImageLayout).
// Exit: 0 done, 1 the folder is not laid out (or could not be), 2 asked wrongly.
import DiskImageLayout
import Foundation

func say(_ line: String) {
    FileHandle.standardError.write(Data((line + "\n").utf8))
}

var volume = "Hive"
var check = false
var needPicture = false
var named: String?
var arguments = Array(CommandLine.arguments.dropFirst())
while !arguments.isEmpty {
    let argument = arguments.removeFirst()
    switch argument {
    case "--picture-size":
        print("\(DiskImageLayout.hivePictureSize.width) \(DiskImageLayout.hivePictureSize.height)")
        exit(0)
    case "--picture-name":
        print(DiskImageLayout.hivePicture)
        exit(0)
    case "--check":
        check = true
    case "--need-picture":
        needPicture = true
    case "--volume":
        guard !arguments.isEmpty else {
            say("dmglayout: --volume needs a name")
            exit(2)
        }
        volume = arguments.removeFirst()
    case "-h", "--help":
        print("""
        dmglayout FOLDER            write FOLDER/.DS_Store: Hive.dmg's window
        dmglayout --check FOLDER    say whether FOLDER carries exactly that layout
        dmglayout --picture-size    print the picture's width and height in points
        dmglayout --picture-name    print the picture's file name
          --volume NAME             the volume's name (default Hive)
          --need-picture            fail when FOLDER holds no \(DiskImageLayout.hivePicture)
        """)
        exit(0)
    default:
        guard !argument.hasPrefix("-"), named == nil else {
            say("dmglayout: unknown option \(argument) (see --help)")
            exit(2)
        }
        named = argument
    }
}
guard let named else {
    say("dmglayout: name the folder the image is made from (see --help)")
    exit(2)
}
let folder = URL(fileURLWithPath: named, isDirectory: true)
var isFolder: ObjCBool = false
guard FileManager.default.fileExists(atPath: folder.path, isDirectory: &isFolder), isFolder.boolValue else {
    say("dmglayout: \(named) is not a folder")
    exit(2)
}

do {
    if check {
        print("laid out: " + (try DiskImageLayout.checkHive(in: folder, volume: volume, needPicture: needPicture)))
    } else {
        print(try DiskImageLayout.layOutHive(in: folder, volume: volume, needPicture: needPicture))
    }
} catch {
    say("dmglayout: \(error)")
    exit(1)
}
