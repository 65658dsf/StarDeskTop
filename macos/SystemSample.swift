import Darwin
import Foundation

/// Sample only while a status card is on the desktop or being previewed.
struct SystemSample {
    let uptime: Double
    let cpu: [UInt32]
    let network: [String: (received: UInt32, sent: UInt32)]
    let memory: Double?
    let disks: [(name: String, used: Double)]

    static func read() -> SystemSample {
        let host = mach_host_self()
        defer { mach_port_deallocate(mach_task_self_, host) }
        var load = host_cpu_load_info()
        var size = mach_msg_type_number_t(MemoryLayout.size(ofValue: load) / MemoryLayout<integer_t>.size)
        let result = withUnsafeMutablePointer(to: &load) { p in
            p.withMemoryRebound(to: integer_t.self, capacity: Int(size)) {
                host_statistics(host, HOST_CPU_LOAD_INFO, $0, &size)
            }
        }
        let t = load.cpu_ticks
        let cpu: [UInt32] = result == KERN_SUCCESS ? [t.0, t.1, t.2, t.3] : []
        var vm = vm_statistics64()
        size = mach_msg_type_number_t(MemoryLayout.size(ofValue: vm) / MemoryLayout<integer_t>.size)
        let status = withUnsafeMutablePointer(to: &vm) { p in
            p.withMemoryRebound(to: integer_t.self, capacity: Int(size)) {
                host_statistics64(host, HOST_VM_INFO64, $0, &size)
            }
        }
        let pages = Double(vm.active_count) + Double(vm.wire_count) + Double(vm.compressor_page_count)
        let memory = min(1, pages * Double(vm_kernel_page_size) / Double(ProcessInfo.processInfo.physicalMemory))
        var traffic = [String: (received: UInt32, sent: UInt32)]()
        var head: UnsafeMutablePointer<ifaddrs>?
        if getifaddrs(&head) == 0, let first = head {
            defer { freeifaddrs(first) }
            var next: UnsafeMutablePointer<ifaddrs>? = first
            while let current = next {
                let entry = current.pointee
                next = entry.ifa_next
                guard let address = entry.ifa_addr, Int32(address.pointee.sa_family) == AF_LINK,
                      entry.ifa_flags & UInt32(IFF_UP) != 0, let raw = entry.ifa_data else { continue }
                let name = String(cString: entry.ifa_name)
                guard name.hasPrefix("en") || name.hasPrefix("pdp_ip") else { continue }
                let data = raw.assumingMemoryBound(to: if_data.self).pointee
                traffic[name] = (data.ifi_ibytes, data.ifi_obytes)
            }
        }
        let manager = FileManager.default
        let keys: Set<URLResourceKey> = [.volumeTotalCapacityKey, .volumeAvailableCapacityKey, .volumeNameKey, .volumeIsLocalKey]
        let volumes = manager.mountedVolumeURLs(includingResourceValuesForKeys: Array(keys), options: .skipHiddenVolumes) ?? []
        var disks = [(name: String, used: Double)]()
        for url in volumes {
            guard let info = try? url.resourceValues(forKeys: keys), info.volumeIsLocal == true,
                  let total = info.volumeTotalCapacity, total > 0, let free = info.volumeAvailableCapacity else { continue }
            disks.append((info.volumeName ?? url.lastPathComponent, max(0, 1 - Double(free) / Double(total))))
        }
        return SystemSample(uptime: ProcessInfo.processInfo.systemUptime, cpu: cpu, network: traffic,
                            memory: status == KERN_SUCCESS ? memory : nil, disks: disks)
    }

    func utilization(since previous: SystemSample?) -> Double? {
        guard let previous, cpu.count == 4, previous.cpu.count == 4 else { return nil }
        let delta = zip(cpu, previous.cpu).map { Double($0.0 &- $0.1) }
        let sum = delta.reduce(0, +)
        guard sum > 0 else { return nil }
        return 1 - delta[Int(CPU_STATE_IDLE)] / sum
    }

    func rates(since previous: SystemSample?) -> (String, String)? {
        guard let previous, uptime > previous.uptime else { return nil }
        var received = 0.0, sent = 0.0
        var matched = false
        for (name, value) in network {
            guard let old = previous.network[name] else { continue }
            matched = true
            received += Double(value.received &- old.received)
            sent += Double(value.sent &- old.sent)
        }
        func format(_ bytes: Double) -> String {
            let rate = bytes / (uptime - previous.uptime)
            if rate < 1024 { return String(format: "%.0f B/s", rate) }
            if rate < 1_048_576 { return String(format: "%.1f KB/s", rate / 1024) }
            return String(format: "%.1f MB/s", rate / 1_048_576)
        }
        return matched ? (format(received), format(sent)) : nil
    }
}
