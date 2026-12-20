#!/usr/bin/env python3
"""Controllable transport for bridge integration tests.

Pass echo, structured-reply, fail, malformed, extra, or hang as the first argument. The echo
mode returns a plain reply bound to the input message and sender.
"""
import json
import sys
import time

mode = sys.argv[1]
envelope = json.load(sys.stdin)
if mode == "echo":
    json.dump({"reply_to": envelope["message_id"], "to": envelope["from"],
               "subject": "Re: " + envelope["subject"], "body": envelope["body"]}, sys.stdout)
    sys.stdout.write("\n")
elif mode == "structured-reply":
    json.dump({"reply_to": envelope["message_id"], "to": envelope["from"],
               "subject": "Re: " + envelope["subject"],
               "structured": {"kind": "test"}}, sys.stdout)
    sys.stdout.write("\n")
elif mode == "fail":
    sys.stderr.write("mock transport failure\n")
    sys.exit(1)
elif mode == "malformed":
    sys.stdout.write("{invalid json\n")
elif mode == "extra":
    sys.stdout.write('{}\n{}\n')
elif mode == "hang":
    time.sleep(3600)
else:
    sys.stderr.write("unknown mock transport mode\n")
    sys.exit(2)
