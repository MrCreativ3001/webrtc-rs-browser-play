use std::{io::Cursor, ops::Range, sync::Arc, time::Duration};

use actix_web::web::Bytes;
use bytes::BytesMut;
use memchr::memmem::find_iter;
use tokio::{fs, spawn, sync::Notify, time::interval};
use webrtc::{
    api::media_engine::{MIME_TYPE_H264, MIME_TYPE_HEVC, MediaEngine},
    interceptor::registry::Registry,
    peer_connection::{
        RTCPeerConnection, configuration::RTCConfiguration,
        peer_connection_state::RTCPeerConnectionState,
    },
    rtp::{
        codecs::{
            h264::{ANNEXB_NALUSTART_CODE, H264Payloader},
            h265::RTP_OUTBOUND_MTU,
        },
        header::Header,
        packet::Packet,
        packetizer::Payloader,
    },
    rtp_transceiver::rtp_codec::RTCRtpCodecCapability,
    track::track_local::{TrackLocalWriter, track_local_static_rtp::TrackLocalStaticRTP},
};
use webrtc_rs_browser_play::{
    RtcConnection,
    video::{h264::H264Reader, h265::payloader::H265Payloader},
};

pub const FPS: f64 = 60.0;
pub const CODEC: &str = MIME_TYPE_H264;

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

        let file = fs::read("./samples/video.h264").await.expect("read file");

        let mut ticker = interval(Duration::from_secs_f64(1.0 / FPS));

        let mut sender = RtpSender::new(track);
        let connected = self.connected.clone();
        match CODEC {
            MIME_TYPE_H264 => {
                spawn(async move {
                    let reader = Cursor::new(file);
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
                    let h265_nals = find_iter(&file, &ANNEXB_NALUSTART_CODE);
                    let mut payloader = H265Payloader::default();

                    let mut previous_nal = 0;

                    connected.notified().await;
                    println!("sending video");

                    let mut frames = 0;
                    for next_nal in h265_nals {
                        if next_nal == 0 {
                            continue;
                        }

                        let range = (previous_nal + ANNEXB_NALUSTART_CODE.len())..next_nal;
                        let data = &file[range];

                        let packets = payloader
                            .payload(RTP_OUTBOUND_MTU - 12, &Bytes::copy_from_slice(data))
                            .expect("failed to payload");

                        sender
                            .send(packets, (frames as f64 / FPS * 90000.0) as u32)
                            .await;

                        previous_nal = next_nal;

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
