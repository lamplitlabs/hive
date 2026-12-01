// The first thing `serve` does. macOS ties Screen Recording and
// Accessibility to the program it holds responsible for a process, and a
// program started by an agent's shell is `hive`'s responsibility. So the
// helper starts itself again in place, disclaimed: the same pid, the same
// stdin and stdout, and macOS holds it responsible for itself.

import Darwin
import Foundation

let disclaimMarker = "HIVE_COMPUTER_DISCLAIMED"

// MARK: Exception ports

// Whoever starts a process can give it exception ports of its own
// (posix_spawnattr_setexceptionports_np). When the process then faults,
// the kernel sends that port a message holding the process's task port,
// which can write its memory and run its threads: measured on macOS 27.0.1
// against a program signed as this one is (ad hoc, hardened runtime). So
// the first thing the helper does, in every mode, is drop every exception
// port it was started with. A fault before this line runs is not covered:
// see the report of this work.

/// Bits 1 to 13: every kind of exception, with CRASH and CORPSE_NOTIFY.
private let everyException = exception_mask_t(0x3FFE)
#if arch(arm64)
private let noThreadState = thread_state_flavor_t(5)
#else
private let noThreadState = thread_state_flavor_t(13)
#endif

func dropInheritedExceptionPorts() {
    _ = task_set_exception_ports(mach_task_self_, everyException, mach_port_t(MACH_PORT_NULL),
                                 EXCEPTION_DEFAULT, noThreadState)
    let thread = mach_thread_self()
    _ = thread_set_exception_ports(thread, everyException, mach_port_t(MACH_PORT_NULL),
                                   EXCEPTION_DEFAULT, noThreadState)
    mach_port_deallocate(mach_task_self_, thread)
}

/// How many exception ports the task still has; -1 when that cannot be read.
func exceptionPortsLeft() -> Int {
    var masks = [exception_mask_t](repeating: 0, count: 32)
    var ports = [mach_port_t](repeating: 0, count: 32)
    var behaviors = [exception_behavior_t](repeating: 0, count: 32)
    var flavors = [thread_state_flavor_t](repeating: 0, count: 32)
    var count = mach_msg_type_number_t(32)
    guard task_get_exception_ports(mach_task_self_, everyException, &masks, &count, &ports, &behaviors, &flavors) == KERN_SUCCESS
    else { return -1 }
    return ports.prefix(Int(count)).filter { $0 != mach_port_t(MACH_PORT_NULL) && $0 != mach_port_t.max }.count
}

/// RTLD_DEFAULT is ((void *)-2) on Darwin.
private let anyImage = UnsafeMutableRawPointer(bitPattern: -2)

private typealias ResponsibleFunction = @convention(c) (pid_t) -> pid_t
private typealias DisclaimFunction = @convention(c) (UnsafeMutablePointer<posix_spawnattr_t?>?, Int32) -> Int32

/// macOS holds this process responsible for itself. False when that cannot
/// be told: a permission is then never used.
func selfResponsible() -> Bool {
    guard let symbol = dlsym(anyImage, "responsibility_get_pid_responsible_for_pid") else { return false }
    let responsible = unsafeBitCast(symbol, to: ResponsibleFunction.self)
    return responsible(getpid()) == getpid()
}

/// The executable of a process, "" when it cannot be read.
func pathOfProcess(_ pid: pid_t) -> String {
    var buffer = [CChar](repeating: 0, count: Int(4 * MAXPATHLEN))
    let length = proc_pidpath(pid, &buffer, UInt32(buffer.count))
    guard length > 0 else { return "" }
    return String(cString: buffer)
}

/// What the helper is started with again: the words the Rust client passes,
/// nothing a caller added to steer a framework.
private let keptEnvironment = ["HOME", "USER", "LOGNAME", "TMPDIR", "PATH", "LANG", "LC_ALL", "LC_CTYPE"]

/// The names of the environment this process was started with, as the
/// kernel keeps them: what the caller passed, before any framework added
/// its own. nil when the kernel does not say.
private func startEnvironmentNames() -> [String]? {
    var mib: [Int32] = [CTL_KERN, KERN_PROCARGS2, getpid()]
    var size = 0
    guard sysctl(&mib, 3, nil, &size, nil, 0) == 0, size > 4 else { return nil }
    var buffer = [UInt8](repeating: 0, count: size)
    guard sysctl(&mib, 3, &buffer, &size, nil, 0) == 0, size > 4 else { return nil }
    let argc = buffer.withUnsafeBytes { $0.load(as: Int32.self) }
    // The executable's path, its padding, then argc arguments.
    var i = 4
    while i < size, buffer[i] != 0 { i += 1 }
    while i < size, buffer[i] == 0 { i += 1 }
    var seen: Int32 = 0
    while seen < argc, i < size {
        while i < size, buffer[i] != 0 { i += 1 }
        i += 1
        seen += 1
    }
    guard seen == argc else { return nil }
    var names: [String] = []
    while i < size, buffer[i] != 0 {
        let start = i
        while i < size, buffer[i] != 0 { i += 1 }
        let entry = buffer[start..<i]
        names.append(String(decoding: entry.prefix { $0 != 0x3D }, as: UTF8.self))
        i += 1
    }
    return names
}

/// The helper was started with a variable it does not pass on. Some steer
/// the frameworks it loads (one of them silences the unified log), so the
/// helper never works with them.
func foreignEnvironment() -> Bool {
    // Core Foundation adds this one itself when the process starts.
    let names = startEnvironmentNames()
        ?? ProcessInfo.processInfo.environment.keys.filter { $0 != "__CF_USER_TEXT_ENCODING" }
    return names.contains { $0 != disclaimMarker && !keptEnvironment.contains($0) }
}

/// Starts the helper again in place, once, disclaimed and with a clean
/// environment, when macOS does not hold it responsible for itself or it
/// was started with more than the helper passes on. Returns when neither
/// is so, when it was started again already (the marker; never twice, so
/// this cannot loop), or when it cannot be started again. The caller then
/// reads `selfResponsible()` and `foreignEnvironment()` and refuses what
/// needs a permission when either is wrong: a caller that sets the marker
/// itself gets a helper that refuses.
func restartDisclaimedIfNeeded() {
    guard getenv(disclaimMarker) == nil, foreignEnvironment() || !selfResponsible() else { return }
    guard let symbol = dlsym(anyImage, "responsibility_spawnattrs_setdisclaim") else { return }
    let disclaim = unsafeBitCast(symbol, to: DisclaimFunction.self)
    let path = pathOfProcess(getpid())
    guard !path.isEmpty else { return }

    var attributes: posix_spawnattr_t?
    guard posix_spawnattr_init(&attributes) == 0 else { return }
    defer { posix_spawnattr_destroy(&attributes) }
    // In place of this process, with nothing open but stdin, stdout, stderr.
    guard posix_spawnattr_setflags(&attributes, Int16(POSIX_SPAWN_SETEXEC | POSIX_SPAWN_CLOEXEC_DEFAULT)) == 0,
          disclaim(&attributes, 1) == 0
    else { return }

    var actions: posix_spawn_file_actions_t?
    guard posix_spawn_file_actions_init(&actions) == 0 else { return }
    defer { posix_spawn_file_actions_destroy(&actions) }
    for descriptor in [STDIN_FILENO, STDOUT_FILENO, STDERR_FILENO] where fcntl(descriptor, F_GETFD) != -1 {
        posix_spawn_file_actions_addinherit_np(&actions, descriptor)
    }

    var environment: [String] = []
    for name in keptEnvironment {
        if let value = getenv(name) { environment.append("\(name)=\(String(cString: value))") }
    }
    environment.append("\(disclaimMarker)=1")

    var argv: [UnsafeMutablePointer<CChar>?] = CommandLine.arguments.map { strdup($0) }
    argv.append(nil)
    var envp: [UnsafeMutablePointer<CChar>?] = environment.map { strdup($0) }
    envp.append(nil)
    var pid: pid_t = 0
    // On success this does not return: the process image is replaced.
    _ = posix_spawn(&pid, path, &actions, &attributes, &argv, &envp)
    argv.forEach { free($0) }
    envp.forEach { free($0) }
}
