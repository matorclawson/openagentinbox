"""Unintegrated bounded capture buffer; process lifecycle remains caller-owned."""

class OutputLimitExceeded(Exception):
    pass

class Capture:
    def __init__(self, limit):
        if type(limit) is not int or limit < 0:
            raise ValueError('invalid capture limit')
        self._limit = limit
        self._data = bytearray()
        self._overflow = False

    def append(self, chunk):
        if not isinstance(chunk, bytes):
            raise TypeError('capture expects bytes')
        if self._overflow:
            raise OutputLimitExceeded()
        if len(chunk) > self._limit - len(self._data):
            self._overflow = True
            self._data.clear()
            raise OutputLimitExceeded()
        self._data.extend(chunk)

    def value(self):
        if self._overflow:
            raise OutputLimitExceeded()
        return bytes(self._data)
