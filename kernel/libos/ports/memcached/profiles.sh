# SPDX-License-Identifier: MPL-2.0
# Public build modes. Keep the implicit Memcached default for existing callers.
guest_profiles=(
    object-read object-file object-map object-event object-both object-poll object-batch
    memcached ipc clock dma-check sqlite sqlite-ext2 smp-check rollback-check
    multi-read-check exit-read-check withdraw-check ext2-recovery-check
    graph-bfs graph-bfs-http thumbnailer thumbnailer-http iperf3
    nginx nginx-quit-check redis sqlite-speedtest
)

guest_profile() {
    local name
    # Experimental modes stay separate from the 28 public baselines.
    for name in "${guest_profiles[@]}" redis-rdb redis-aof redis-aof-default object-private; do
        [[ $name == "$1" ]] || continue
        service=$name
        features=(--no-default-features --features "$name")
        case $name in
            memcached) features=() ;;
            iperf3) features=(--features iperf3) ;;
            ipc) service=local-ipc ;;
            sqlite) service=sqlite-elf ;;
            sqlite-ext2) service=sqlite-elf-ext2 ;;
        esac
        return 0
    done
    echo "Unknown guest profile: $1" >&2
    return 2
}
