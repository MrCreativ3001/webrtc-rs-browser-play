
# webrtc-rs-play-browser
An example showing how to play a video with [webrtc rs](https://github.com/webrtc-rs/webrtc/) to a browser.

These are the examples:
- [play_file / play_file_payloader](#play_file--play_file_payloader): Play a file from a raw annex b prefixed file
- [forward udp](#): Forward raw udp packets

## play_file / play_file_payloader
Get yourself a video and change the codec variable based on the codec you want to use:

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
ffmpeg -i $INPUT_FILE -an -c:v libx265 -bsf:v hevc_mp4toannexb -b:v 2M -max_delay 0 -bf 0 video.h265
```

## forward_udp

### MIME_TYPE_H264
Example gstreamer pipeline for playing the test source:

```
gst-launch-1.0 videotestsrc is-live=true pattern=smpte ! x264enc tune=zerolatency bitrate=500 speed-preset=ultrafast key-int-max=60 ! rtph264pay config-interval=1 pt=96 ! udpsink host=127.0.0.1 port=8001
```

### MIME_TYPE_H265
Example gstreamer pipeline for playing the test source:

```
gst-launch-1.0 videotestsrc is-live=true pattern=smpte ! x265enc tune=zerolatency bitrate=500 speed-preset=ultrafast key-int-max=20 ! rtph265pay config-interval=1 pt=96 ! udpsink host=127.0.0.1 port=8001
```