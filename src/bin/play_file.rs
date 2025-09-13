use std::{io::Cursor, sync::Arc, time::Duration};

use tokio::{fs, spawn, sync::Notify, time::interval};
use webrtc::{
    api::media_engine::{MIME_TYPE_H264, MIME_TYPE_HEVC, MediaEngine},
    interceptor::registry::Registry,
    media::{Sample, io::h264_reader::H264Reader},
    peer_connection::{
        RTCPeerConnection, configuration::RTCConfiguration,
        peer_connection_state::RTCPeerConnectionState,
    },
    rtp_transceiver::rtp_codec::RTCRtpCodecCapability,
    track::track_local::track_local_static_sample::TrackLocalStaticSample,
};
use webrtc_rs_browser_play::{CODEC, FPS, RtcConnection, video::h265::reader::H265Reader};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    webrtc_rs_browser_play::main::<VideoConnection>().await
}

#[derive(Debug, Default)]
pub struct VideoConnection {
    connected: Arc<Notify>,
}

impl RtcConnection for VideoConnection {
    async fn init(
        &mut self,
        _media_engine: &mut MediaEngine,
        _registry: &mut Registry,
    ) -> RTCConfiguration {
        RTCConfiguration {
            ..Default::default()
        }
    }

    async fn init_connection(&self, connection: &RTCPeerConnection) {
        // Video track
        let track = Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability {
                mime_type: CODEC.to_string(),
                ..Default::default()
            },
            "video".to_string(),
            "stream".to_string(),
        ));

        let rtp_sender = connection
            .add_track(track.clone())
            .await
            .expect("add track");

        // Read incoming RTCP packets
        // Before these packets are returned they are processed by interceptors. For things
        // like NACK this needs to be called.
        spawn(async move {
            let mut rtcp_buf = vec![0u8; 1500];
            while let Ok((_, _)) = rtp_sender.read(&mut rtcp_buf).await {}
        });

        let file = fs::read("./samples/video.h264").await.expect("read file");
        let reader = Cursor::new(file);

        let mut ticker = interval(Duration::from_secs_f64(1.0 / FPS));

        let connected = self.connected.clone();
        match CODEC {
            MIME_TYPE_H264 => {
                spawn(async move {
                    let mut h264 = H264Reader::new(reader, 1_000_000);

                    connected.notified().await;
                    println!("sending video");

                    while let Ok(nal) = h264.next_nal() {
                        track
                            .write_sample(&Sample {
                                data: nal.data.freeze(),
                                duration: Duration::from_secs(1),
                                ..Default::default()
                            })
                            .await
                            .expect("write sample");

                        ticker.tick().await;
                    }

                    println!("finished video");
                });
            }
            MIME_TYPE_HEVC => {
                spawn(async move {
                    let mut h265 = H265Reader::new(reader, 1_000_000);

                    connected.notified().await;
                    println!("sending video");

                    while let Ok(Some(nal)) = h265.next_nal() {
                        track
                            .write_sample(&Sample {
                                // nalu including start code
                                data: nal.full.freeze(),
                                duration: Duration::from_secs(1),
                                ..Default::default()
                            })
                            .await
                            .expect("write sample");

                        ticker.tick().await;
                    }

                    println!("finished video");
                });
            }
            _ => panic!("unable to play codec {CODEC}"),
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        if state == RTCPeerConnectionState::Connected {
            self.connected.notify_waiters();
        }
    }
}
