"""What every generator draws from."""

JSON = {"content-type": "application/json", "x-marvin-client": "1"}

CLIENT = [None, "1", "0", "true", "", "1, 1"]
ORIGIN = [None, "http://localhost:3030", "http://localhost:3130", "http://127.0.0.1:3130",
          "http://127.0.0.1", "https://localhost", "http://[::1]:3030", "http://[::1]",
          "http://evil.example", "http://localhost.evil.example", "null", "", "localhost:3030",
          "http://LOCALHOST:1", "http://127.1", "http://0.0.0.0", "file://localhost/x",
          "http://user@localhost", "http://[0:0::1]", "http://localhost%2eevil", "ftp://localhost"]
SITE = [None, "same-origin", "same-site", "cross-site", "none", "", "Same-Origin"]


def csrf_headers(rng, base=None):
    """Mostly allowed; otherwise any combination."""
    headers = [("content-type", "application/json")]
    if base is not None:
        headers = list(base)
    if rng.random() < 0.82:
        headers.append(("x-marvin-client", "1"))
        if rng.random() < 0.3:
            headers.append(("origin", rng.choice(ORIGIN[1:5])))
        return headers
    client = rng.choice(CLIENT)
    if client is not None:
        headers.append(("x-marvin-client", client))
    for name, values in (("origin", ORIGIN), ("referer", ORIGIN), ("sec-fetch-site", SITE)):
        value = rng.choice(values)
        if value is not None:
            headers.append((name, value))
            if rng.random() < 0.08:
                headers.append((name, rng.choice(values[1:])))
    return headers
