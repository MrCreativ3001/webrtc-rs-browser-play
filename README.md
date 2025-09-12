
# webrtc-rs-play-browser
An example showing how to play a video from a disk with [webrtc rs](https://github.com/webrtc-rs/webrtc/) to a browser.

## Create samples
Get yourself a video and change the codec variable based on the codec you want to use:

### MIME_TYPE_H264
Video must be under `samples/video.h264`

ffmpeg convert command:
```
ffmpeg -i $INPUT_FILE -an -c:v libx264 -bsf:v h264_mp4toannexb -b:v 2M -max_delay 0 -bf 0 output.h264
```