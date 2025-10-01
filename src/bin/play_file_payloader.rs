use std::{io::Cursor, ops::Range, sync::Arc, time::Duration};

use actix_web::web::Bytes;
use base64::{Engine, engine::general_purpose};
use bytes::BytesMut;
use tokio::{fs, spawn, sync::Notify, time::interval};
use webrtc::{
    api::media_engine::{MIME_TYPE_H264, MIME_TYPE_HEVC, MediaEngine},
    interceptor::registry::Registry,
    peer_connection::{
        RTCPeerConnection, configuration::RTCConfiguration,
        peer_connection_state::RTCPeerConnectionState,
    },
    rtp::{
        codecs::{h264::H264Payloader, h265::RTP_OUTBOUND_MTU},
        header::Header,
        packet::Packet,
        packetizer::Payloader,
    },
    rtp_transceiver::rtp_codec::{RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType},
    track::track_local::{TrackLocalWriter, track_local_static_rtp::TrackLocalStaticRTP},
};
use webrtc_rs_browser_play::{
    CODEC, FPS, RtcConnection, file_name,
    video::{
        h264::H264Reader,
        h265::{
            payloader::H265Payloader,
            reader::{H265Reader, NalUnitType},
        },
    },
};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    webrtc_rs_browser_play::main::<VideoConnection>().await
}

#[derive(Debug)]
pub struct VideoConnection {
    codec: RTCRtpCodecCapability,
    connected: Arc<Notify>,
}

impl Default for VideoConnection {
    fn default() -> Self {
        Self {
            codec: RTCRtpCodecCapability {
                mime_type: CODEC.to_string(),
                ..Default::default()
            },
            connected: Default::default(),
        }
    }
}

impl RtcConnection for VideoConnection {
    async fn init(
        &mut self,
        media_engine: &mut MediaEngine,
        _registry: &mut Registry,
    ) -> RTCConfiguration {
        if CODEC == MIME_TYPE_HEVC {
            // find the first sps,vps,pps
            let file = fs::read(file_name(CODEC).expect("file name"))
                .await
                .expect("read file");
            let reader = Cursor::new(file);
            let mut h265 = H265Reader::new(reader, 1_000_000);

            let mut vps = None;
            let mut sps = None;
            let mut pps = None;

            while (vps.is_none() || sps.is_none() | pps.is_none())
                && let Ok(Some(nal)) = h265.next_nal()
            {
                let bytes =
                    trim_bytes_to_range(nal.full, nal.header_range.start..nal.payload_range.end);

                match nal.header.nal_unit_type {
                    NalUnitType::VpsNut => {
                        vps = Some(bytes);
                    }
                    NalUnitType::SpsNut => {
                        sps = Some(bytes);
                    }
                    NalUnitType::PpsNut => {
                        pps = Some(bytes);
                    }
                    _ => {}
                }
            }

            if vps.is_none() || sps.is_none() | pps.is_none() {
                panic!("didn't find vps,sps,pps");
            }

            let vps_b64 = general_purpose::STANDARD.encode(vps.unwrap());
            let sps_b64 = general_purpose::STANDARD.encode(sps.unwrap());
            let pps_b64 = general_purpose::STANDARD.encode(pps.unwrap());

            self.codec = RTCRtpCodecCapability {
                mime_type: MIME_TYPE_HEVC.to_owned(),
                clock_rate: 90000,
                channels: 0,
                sdp_fmtp_line: format!(
                    "profile-space=0;profile-id=1;tier-flag=0;level-id=120; sprop-vps={vps_b64}; sprop-sps={sps_b64}; sprop-pps={pps_b64}"
                ),
                rtcp_feedback: vec![],
            };
        }
        println!("Codec: {:?}", self.codec);

        // add the codec
        media_engine
            .register_codec(
                RTCRtpCodecParameters {
                    capability: self.codec.clone(),
                    payload_type: 126,
                    ..Default::default()
                },
                RTPCodecType::Video,
            )
            .expect("add codec");

        RTCConfiguration {
            ..Default::default()
        }
    }

    async fn init_connection(&self, connection: &RTCPeerConnection) {
        // Video track
        let track = Arc::new(TrackLocalStaticRTP::new(
            self.codec.clone(),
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

        let file = fs::read(file_name(CODEC).expect("file name"))
            .await
            .expect("read file");
        let reader = Cursor::new(file);

        let mut ticker = interval(Duration::from_secs_f64(1.0 / FPS));

        let mut sender = RtpSender::new(track);
        let connected = self.connected.clone();
        match CODEC {
            MIME_TYPE_H264 => {
                spawn(async move {
                    let mut h264 = H264Reader::new(reader, 1_000_000);
                    let mut payloader = H264Payloader::default();

                    connected.notified().await;
                    println!("sending video");

                    let mut frames = 0;
                    while let Ok(Some(nal)) = h264.next_nal() {
                        let bytes = trim_bytes_to_range(
                            nal.full,
                            nal.header_range.start..nal.payload_range.end,
                        );

                        let packets = payloader
                            .payload(RTP_OUTBOUND_MTU - 12, &bytes.freeze())
                            .expect("failed to payload");

                        sender
                            .send(packets, (frames as f64 / FPS * 90000.0) as u32)
                            .await;

                        frames += 1;
                        ticker.tick().await;
                    }

                    println!("finished video");
                });
            }
            MIME_TYPE_HEVC => {
                spawn(async move {
                    let mut h265 = H265Reader::new(reader, 1_000_000);
                    let mut payloader = H265Payloader::default();

                    connected.notified().await;
                    println!("sending video");

                    let mut frames = 0;
                    while let Ok(Some(nal)) = h265.next_nal() {
                        let bytes = trim_bytes_to_range(
                            nal.full,
                            nal.header_range.start..nal.payload_range.end,
                        );

                        let packets = payloader
                            .payload(RTP_OUTBOUND_MTU - 12, &bytes.freeze())
                            .expect("failed to payload");

                        sender
                            .send(packets, (frames as f64 / FPS * 90000.0) as u32)
                            .await;

                        frames += 1;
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

struct RtpSender {
    track: Arc<TrackLocalStaticRTP>,
    sequence_number: u16,
}

impl RtpSender {
    pub fn new(track: Arc<TrackLocalStaticRTP>) -> Self {
        Self {
            track,
            sequence_number: 0,
        }
    }

    pub async fn send(&mut self, packets: Vec<Bytes>, timestamp: u32) {
        let len = packets.len();

        for (i, payload) in packets.into_iter().enumerate() {
            let (any_paused, all_paused) = (
                self.track.any_binding_paused().await,
                self.track.all_binding_paused().await,
            );

            if all_paused {
                // Abort already here to not increment sequence numbers.
                return;
            }
            if any_paused {
                // TODO: maybe warn?
            }

            self.track
                .write_rtp(&Packet {
                    header: Header {
                        version: 2,
                        padding: false,
                        extension: false,
                        marker: i == len - 1,
                        sequence_number: self.sequence_number,
                        timestamp,
                        payload_type: 0,
                        ssrc: 0,
                        ..Default::default()
                    },
                    payload,
                })
                .await
                .expect("write packet");

            self.sequence_number = self.sequence_number.wrapping_add(1);
        }
    }
}

fn trim_bytes_to_range(mut buf: BytesMut, range: Range<usize>) -> BytesMut {
    if range.start > 0 {
        let _ = buf.split_to(range.start);
    }

    if range.end - range.start < buf.len() {
        let _ = buf.split_off(range.end - range.start);
    }

    buf
}
