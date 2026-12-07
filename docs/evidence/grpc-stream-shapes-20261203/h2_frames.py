"""Match successful socket writes to HTTP/2 frame byte ranges in a verified one-connection trace."""
from collections import Counter, defaultdict
import hashlib
import re


def buffer_bytes(value):
    if not re.fullmatch(r'(?:\\x[0-9a-f]{2})*', value):
        raise ValueError('expected a complete strace hex buffer')
    return bytes.fromhex(value.replace(r'\x', ''))


def socket_bytes(name, args, result):
    if name == 'writev':
        entries = re.findall(r'iov_base="([^"]*)", iov_len=(\d+)', args)
        count = re.search(r'\], (\d+)\)\s+=', args)
        if not count or len(entries) != int(count[1]):
            raise ValueError('truncated writev array')
        parts = [buffer_bytes(value) for value, length in entries]
        if any(len(p) != int(n) for p, (_, n) in zip(parts, entries)):
            raise ValueError('truncated writev segment')
        value = b''.join(parts)
    elif name in ('sendto', 'write', 'recvfrom'):
        match = re.match(r'[^,]+, "([^"]*)",', args)
        if not match:
            raise ValueError('truncated scalar syscall buffer')
        value = buffer_bytes(match[1])
    else:
        raise ValueError('unrecognized socket operation: ' + name)
    if result > len(value):
        raise ValueError('truncated successful syscall')
    return value[:result]  # short writes consume only this prefix, including within an iovec


def frame_ranges(wire, count):
    headers, data, ended = set(), set(), set()
    frames = []
    offset = 0
    types = {0: 'DATA', 1: 'HEADERS', 4: 'SETTINGS', 6: 'PING', 8: 'WINDOW_UPDATE'}
    while offset < len(wire):
        header = wire[offset:offset + 9]
        if len(header) != 9:
            raise ValueError('truncated HTTP/2 frame header')
        length = int.from_bytes(header[:3], 'big')
        kind, flags = header[3:5]
        stream = int.from_bytes(header[5:], 'big') & 0x7fffffff
        end = offset + 9 + length
        if end > len(wire):
            raise ValueError('truncated HTTP/2 frame body')
        label = types.get(kind, f'frame_{kind}')
        if kind == 1:
            if stream in data and flags & 1:
                label = 'trailing_HEADERS'
                ended.add(stream)
            elif stream not in headers and not flags & 1:
                label = 'initial_HEADERS'
                headers.add(stream)
        elif kind == 0:
            data.add(stream)
        frames.append((offset, end, label))
        offset = end
    if not frames or frames[0][2] != 'SETTINGS' or headers != data or headers != ended or len(headers) != count:
        raise ValueError('response frame sequence does not account for every successful RPC')
    return frames


def verified_stream(server, client, count):
    wire = bytearray()
    calls, accepted = [], set()
    for name, args, n in server:
        if name in ('accept', 'accept4'):
            if n >= 0:
                accepted.add(n)
        elif n > 0 and int(re.match(r'\d+', args)[0]) in accepted:
            start = len(wire)
            wire.extend(socket_bytes(name, args, n))
            calls.append((start, len(wire), name))
    peer = b''.join(socket_bytes(name, args, n) for name, args, n in client if n > 0)
    if len(accepted) != 1 or not peer or not wire.startswith(peer):
        raise ValueError(f'cannot verify received bytes against the directional stream ({len(wire)} sent, {len(peer)} received)')
    frames = frame_ranges(wire, count)
    # A server can send connection teardown after the client stops reading.
    # Require independent readback of every response frame before assigning it.
    if any(end > len(peer) and label in ('DATA', 'initial_HEADERS', 'trailing_HEADERS')
           for _, end, label in frames):
        raise ValueError('client did not independently receive all response frames')
    return wire, peer, calls, frames


def classify_frames(server, client, count):
    wire, peer, calls, frames = verified_stream(server, client, count)
    counts = defaultdict(Counter)
    frame_index = 0
    for start, end, name in calls:
        while frames[frame_index][1] <= start:
            frame_index += 1
        index = frame_index
        labels = set()
        while frames[index][0] < end:
            labels.add(frames[index][2])
            if frames[index][1] >= end:
                break
            index += 1
        alignment = 'whole' if (start, end) == (frames[frame_index][0], frames[index][1]) else 'fragment'
        if end > len(peer):
            alignment, labels = 'unverified_suffix', {'unknown'}
        key = (name, alignment, '+'.join(sorted(labels)))
        counts[key]['calls'] += 1
        counts[key]['bytes'] += end - start
        counts[key]['frames_touched'] += index - frame_index + 1
    return dict(sent_bytes=len(wire), verified_bytes=len(peer), wire_sha256=hashlib.sha256(wire).hexdigest(),
                peer_sha256=hashlib.sha256(peer).hexdigest(),
                frames=dict(sorted(Counter(label if end <= len(peer) else 'unknown'
                                           for _, end, label in frames).items())),
                groups=[dict(syscall=k[0], alignment=k[1], frame_types=k[2], **v)
                        for k, v in sorted(counts.items())])
