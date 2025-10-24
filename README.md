
# webrtc-rs-play-browser
An example showing how to play a video with [webrtc rs](https://github.com/webrtc-rs/webrtc/) to a browser.

By default the address `localhost:8000` is used.

These are the examples:
- [play_file / play_file_payloader](#play_file--play_file_payloader): Play a file from a raw annex b prefixed file
- [forward udp](#): Forward raw udp packets

## play_file / play_file_payloader
Get yourself a video and change the codec variable based on the codec you want to use and then run with:
```bash
cargo run --bin play_file
```

### MIME_TYPE_H264
Video must be under `samples/video.h264`

ffmpeg convert command:
```
ffmpeg -i $INPUT_FILE -an -c:v libx264 -bsf:v h264_mp4toannexb -b:v 2M -max_delay 0 -bf 0 video.h264
```

### MIME_TYPE_HEVC (H265)
Video must be under `samples/video.h265`

ffmpeg convert command:
```
ffmpeg -i "$INPUT_FILE" -an -c:v libx265  -pix_fmt yuv420p -bsf:v hevc_mp4toannexb -b:v 2M -max_delay 0 -bf 0 video.h265
```
or
```
gst-launch-1.0 filesrc location=video.mp4 ! decodebin ! videoconvert ! videoscale ! video/x-raw,width=1280,height=720,format=I420 ! x265enc key-int-max=30 ! h265parse stream-format=byte-stream ! filesink location=video.h265
```

## forward_udp

### MIME_TYPE_H264
Example gstreamer pipeline for playing the test source:

```
gst-launch-1.0 videotestsrc is-live=true pattern=smpte ! x264enc ! rtph264pay ! udpsink host=127.0.0.1 port=8001
```

### MIME_TYPE_H265
Example gstreamer pipeline for playing the test source:

```
gst-launch-1.0 videotestsrc is-live=true pattern=smpte ! video/x-raw,width=1280,height=720,format=I420 ! x265enc key-int-max=30 ! rtph265pay config-interval=-1 aggregate-mode=zero-latency ! udpsink host=127.0.0.1 port=8001
```

## Docker
Build the image
```bash
docker build . -t webrtc-rs-test
```

Run the image
```bash
docker run -p 8000:8000 -p 40000-40100:40000-40100/udp webrtc-rs-test
```