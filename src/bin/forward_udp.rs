use std::sync::Arc;

use tokio::{net::UdpSocket, spawn};
use webrtc::{
    api::media_engine::{MIME_TYPE_HEVC, MediaEngine},
    interceptor::registry::Registry,
    peer_connection::{RTCPeerConnection, configuration::RTCConfiguration},
    rtp_transceiver::rtp_codec::RTCRtpCodecCapability,
    track::track_local::{TrackLocalWriter, track_local_static_rtp::TrackLocalStaticRTP},
};
use webrtc_rs_browser_play::{
    CODEC, RtcConnection,
    video::h265::{
        payloader::FuHeader,
        reader::{NalHeader, NalUnitType},
    },
};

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

                let debug = false;
                if CODEC == MIME_TYPE_HEVC && debug {
                    // skip RTP header (assume no CSRCs/extensions for now)
                    let nal_header = &buf[12..];
                    let header = NalHeader::parse([nal_header[0], nal_header[1]]);

                    match header.nal_unit_type {
                        NalUnitType::FragmentationUnit => {
                            // FU-A style: 2-byte FU indicator + 1-byte FU header
                            let fu_header = FuHeader::parse(nal_header[2]);
                            println!(
                                "FU packet: start={} end={} real_type={:?} (outer={:?})",
                                fu_header.start,
                                fu_header.end,
                                fu_header.nal_unit_type,
                                header.nal_unit_type
                            );
                        }
                        NalUnitType::AggregationUnit => {
                            // AP (type=48): after the 2-byte AP header, we have length-prefixed NALUs
                            let mut offset = 2; // start after nal_header
                            while offset + 2 <= nal_header.len() {
                                let len = u16::from_be_bytes([
                                    nal_header[offset],
                                    nal_header[offset + 1],
                                ]) as usize;
                                offset += 2;
                                if offset + len > nal_header.len() {
                                    break; // malformed
                                }
                                let inner = &nal_header[offset..offset + len];
                                if inner.len() >= 2 {
                                    let inner_header = NalHeader::parse([inner[0], inner[1]]);
                                    println!("AP inner NAL: {:?}", inner_header.nal_unit_type);
                                }
                                offset += len;
                            }
                        }
                        _ => {
                            // Single NALU packet
                            println!("Single NALU: {:?}", header.nal_unit_type);
                        }
                    }
                }

                track.write(buf).await.expect("write raw rtp packet");
            }
        });
    }
}
