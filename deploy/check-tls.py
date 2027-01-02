"""Check the live LAN certificate and renewal window using only a supplied CA."""
import argparse
import socket
import ssl
import time


def check(host, port, address, ca, days):
    context = ssl.create_default_context(cafile=ca)
    context.hostname_checks_common_name = False
    with socket.create_connection((address or host, port), timeout=5) as raw:
        with context.wrap_socket(raw, server_hostname=host) as stream:
            cert = stream.getpeercert()
    remaining = ssl.cert_time_to_seconds(cert["notAfter"]) - time.time()
    print(f"{host} certificate expires {cert['notAfter']} ({int(remaining // 86400)} days left)")
    return remaining > days * 86400


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", default="mycloud.home.arpa")
    parser.add_argument("--port", type=int, default=8788)
    parser.add_argument("--address", help="Connect to this address while checking the DNS name")
    parser.add_argument("--ca", required=True, help="Trusted CA PEM")
    parser.add_argument("--days", type=int, default=30)
    args = parser.parse_args()
    if args.days < 0:
        parser.error("days must be non-negative")
    try:
        if not check(**vars(args)):
            parser.exit(1, "Renewal required\n")
    except (OSError, ValueError) as error:
        parser.exit(2, f"TLS verification failed: {error}\n")
