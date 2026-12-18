#!/usr/bin/env python3
"""Upload an arbitrary local video file to a YouTube channel (resumable), and change its privacy.

Unlike youtube_upload.py / youtube_upload_rs (which derive the title from an original video ID and
append "(Enhanced 4K)"), this takes the title and description verbatim — for files that arrive from
outside the pipeline, e.g. a master delivered via SwissTransfer.

Usage:
  yt_upload_file.py auth   [--client auth/client_secret.json] [--token auth/youtube_upload_token_juerg.json]
  yt_upload_file.py upload FILE --title T [--description D] [--privacy private|unlisted|public] [--token ...]
  yt_upload_file.py public VIDEO_ID [--token ...]

auth runs a loopback OAuth flow on port 8095 (8091 tk_push, 8092 li_push, 8093 yt_export,
8094 gmail_send). It prints the consent URL instead of opening a browser; if the browser runs on
another machine, paste the final http://localhost:8095/?... address into `curl` on this one.
The channel is whichever one is picked in Google's account chooser — the script prints it.
Scope `youtube` is requested alongside `youtube.upload`: upload alone cannot change privacy later
(videos.update needs `youtube`).
"""
import argparse
import time

from google.oauth2.credentials import Credentials
from google_auth_oauthlib.flow import InstalledAppFlow
from googleapiclient.discovery import build
from googleapiclient.http import MediaFileUpload

SCOPES = ["https://www.googleapis.com/auth/youtube",
          "https://www.googleapis.com/auth/youtube.upload",
          "https://www.googleapis.com/auth/youtube.readonly"]
DEFAULT_CLIENT = "auth/client_secret.json"
DEFAULT_TOKEN = "auth/youtube_upload_token_juerg.json"


def service(token):
    return build("youtube", "v3", credentials=Credentials.from_authorized_user_file(token))


def cmd_auth(a):
    flow = InstalledAppFlow.from_client_secrets_file(a.client, SCOPES)
    creds = flow.run_local_server(port=8095, open_browser=False, login_hint=a.login_hint,
                                  authorization_prompt_message="AUTH URL: {url}",
                                  prompt="consent", access_type="offline")
    with open(a.token, "w") as f:
        f.write(creds.to_json())
    yt = build("youtube", "v3", credentials=creds)
    for c in yt.channels().list(part="snippet", mine=True).execute().get("items", []):
        print("CHANNEL:", c["id"], c["snippet"]["title"], c["snippet"].get("customUrl"))
    print("TOKEN SAVED:", a.token, flush=True)


def cmd_upload(a):
    body = {"snippet": {"title": a.title, "description": a.description, "categoryId": "1"},
            "status": {"privacyStatus": a.privacy, "selfDeclaredMadeForKids": False}}
    media = MediaFileUpload(a.file, mimetype="video/mp4", chunksize=64 * 1024 * 1024, resumable=True)
    req = service(a.token).videos().insert(part="snippet,status", body=body, media_body=media)
    resp, last, errors = None, -1, 0
    while resp is None:
        try:
            status, resp = req.next_chunk()
            errors = 0
        except Exception as e:  # transient network/5xx: resend the same chunk
            errors += 1
            print("chunk error, retry", errors, e, flush=True)
            if errors > 10:
                raise
            time.sleep(10 * errors)
            continue
        if status and int(status.progress() * 100) != last:
            last = int(status.progress() * 100)
            print(f"upload {last}%", flush=True)
    print("UPLOADED: https://youtu.be/" + resp["id"], flush=True)


def cmd_public(a):
    yt = service(a.token)
    st = yt.videos().list(part="status", id=a.video_id).execute()["items"][0]["status"]
    st["privacyStatus"] = "public"
    yt.videos().update(part="status", body={"id": a.video_id, "status": st}).execute()
    now = yt.videos().list(part="status", id=a.video_id).execute()["items"][0]["status"]
    print("PRIVACY NOW:", now["privacyStatus"], flush=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("auth")
    p.add_argument("--client", default=DEFAULT_CLIENT)
    p.add_argument("--login-hint", default="juerg@davaz.com")
    p.set_defaults(func=cmd_auth)
    p = sub.add_parser("upload")
    p.add_argument("file")
    p.add_argument("--title", required=True)
    p.add_argument("--description", default="")
    p.add_argument("--privacy", default="private", choices=["private", "unlisted", "public"])
    p.set_defaults(func=cmd_upload)
    p = sub.add_parser("public")
    p.add_argument("video_id")
    p.set_defaults(func=cmd_public)
    for s in sub.choices.values():
        s.add_argument("--token", default=DEFAULT_TOKEN)
    a = ap.parse_args()
    a.func(a)


if __name__ == "__main__":
    main()
