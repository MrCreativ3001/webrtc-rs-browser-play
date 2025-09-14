use std::sync::Arc;

use tokio::{net::UdpSocket, spawn};
use webrtc::{
    api::media_engine::MediaEngine,
    interceptor::registry::Registry,
    peer_connection::{RTCPeerConnection, configuration::RTCConfiguration},
    rtp_transceiver::rtp_codec::RTCRtpCodecCapability,
    track::track_local::{TrackLocalWriter, track_local_static_rtp::TrackLocalStaticRTP},
};
use webrtc_rs_browser_play::{CODEC, RtcConnection};

const IP: &str = "0.0.0.0";
const PORT: u16 = 8001;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    webrtc_rs_browser_play::main::<UdpForwardConnection>().await
}

#[derive(Debug, Default)]
pub struct UdpForwardConnection {}

impl RtcConnection for UdpForwardConnection {
    async fn init(
        &mut self,
        media_engine: &mut MediaEngine,
        _registry: &mut Registry,
    ) -> RTCConfiguration {
        media_engine
            .register_default_codecs()
            .expect("add default codecs");

        RTCConfiguration {
            ..Default::default()
        }
    }
    async fn init_connection(&self, connection: &RTCPeerConnection) {
        // Video track
        let track = Arc::new(TrackLocalStaticRTP::new(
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

        spawn(async move {
            let listener = UdpSocket::bind((IP, PORT)).await.expect("bind udp socket");

            // Udp mtu is 1600
            let mut buf = [0; 1600];

            println!("listening for udp packets to forward");
            while let Ok(read) = listener.recv(&mut buf).await {
                let buf = &buf[..read];

                track.write(buf).await.expect("write raw rtp packet");
            }
        });
    }
}
