#!/usr/bin/env python3
"""Replace captured text while preserving control sequences and byte offsets."""
import sys
import unicodedata
from pathlib import Path


def sanitize(data: bytes) -> bytes:
    text = data.decode('utf-8')
    out = []
    i = 0
    while i < len(text):
        c = text[i]
        if c == '\x1b':
            start = i
            i += 1
            if i == len(text):
                raise ValueError('incomplete escape')
            kind = text[i]
            i += 1
            if kind == '[':
                while i < len(text) and not ('@' <= text[i] <= '~'):
                    i += 1
                i += 1
            elif kind in ']PX^_':
                while i < len(text) and text[i] != '\x07' and text[i:i+2] != '\x1b\\':
                    i += 1
                i += 2 if text[i:i+2] == '\x1b\\' else 1
            elif ' ' <= kind <= '/':
                while i < len(text) and ' ' <= text[i] <= '/':
                    i += 1
                i += 1
            if i > len(text):
                raise ValueError('incomplete escape sequence')
            sequence = text[start:i]
            if kind in ']PX^_' and sequence != '\x1b]9;4;3;\x07':
                raise ValueError('unapproved control string may contain captured text')
            out.append(sequence)
            continue
        i += 1
        if ord(c) < 32 or ord(c) == 127:
            out.append(c)
        elif c == ' ':
            out.append(' ')
        else:
            n = len(c.encode('utf-8'))
            width = 0 if unicodedata.combining(c) else 2 if unicodedata.east_asian_width(c) in 'WF' else 1
            replacements = {(1, 1): 'x', (2, 1): 'é', (2, 0): '\u0301', (3, 1): '•', (3, 2): '中', (3, 0): '\u20dd', (4, 1): '𝄞', (4, 2): '🟦'}
            if (n, width) not in replacements:
                raise ValueError(f'unsupported character width/length: {n}/{width}')
            out.append('.,:;_-+=~!@#$%^&'[ord(c) % 16] if n == 1 else replacements[n, width])
    result = ''.join(out).encode('utf-8')
    assert len(result) == len(data)
    return result


if __name__ == '__main__':
    Path(sys.argv[2]).write_bytes(sanitize(Path(sys.argv[1]).read_bytes()))
