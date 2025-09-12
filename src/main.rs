use std::{
    io::Cursor,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use actix_files::Files;
use actix_web::{App, Error, HttpRequest, HttpResponse, HttpServer, get, rt::spawn, web::Payload};
use actix_ws::Message;
use serde::{Deserialize, Serialize};
use tokio::{
    fs,
    sync::{
        Notify,
        mpsc::{Sender, channel},
    },
};
use webrtc::{
    api::{
        APIBuilder,
        interceptor_registry::register_default_interceptors,
        media_engine::{MIME_TYPE_H264, MIME_TYPE_HEVC, MediaEngine},
    },
    ice_transport::ice_candidate::{RTCIceCandidate, RTCIceCandidateInit},
    interceptor::registry::Registry,
    media::{Sample, io::h264_reader::H264Reader},
    peer_connection::{
        RTCPeerConnection,
        configuration::RTCConfiguration,
        peer_connection_state::RTCPeerConnectionState,
        sdp::{sdp_type::RTCSdpType, session_description::RTCSessionDescription},
        signaling_state::RTCSignalingState,
    },
    rtp_transceiver::rtp_codec::RTCRtpCodecCapability,
    track::track_local::track_local_static_sample::TrackLocalStaticSample,
};

pub const CODEC: &str = MIME_TYPE_H264;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    HttpServer::new(|| {
        App::new()
            .service(signaling_ws)
            .service(Files::new("/", "static").index_file("index.html"))
    })
    .bind(("127.0.0.1", 8080))?
    .run()
    .await
}

#[get("/signaling")]
async fn signaling_ws(request: HttpRequest, payload: Payload) -> Result<HttpResponse, Error> {
    let (response, session, stream) = actix_ws::handle(&request, payload)?;

    spawn(async move {
        let mut stream = stream;
        let mut session = session;

        let (sender, mut send_receiver) = channel(10);
        spawn(async move {
            while let Some(signaling_message) = send_receiver.recv().await {
                let text =
                    serde_json::to_string(&signaling_message).expect("serialize signaling message");

                session.text(text).await.expect("send signaling message");
            }
        });

        let peer = RtcConnection::new(sender).await;

        while let Some(Ok(message)) = stream.recv().await {
            let text = match message {
                Message::Text(value) => value,
                _ => {
                    panic!("message is not text: {:?}", message)
                }
            };
            let signaling_message =
                serde_json::from_str(&text).expect("deserialize signaling message");

            peer.on_ws_message(signaling_message).await;
        }
    });

    Ok(response)
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SignalingMessage {
    Description(RTCSessionDescription),
    IceCandidate(RTCIceCandidateInit),
}

struct RtcConnection {
    send_ws_message: Sender<SignalingMessage>,
    making_offer: AtomicBool,
    is_setting_remote_answer: AtomicBool,
    peer: Arc<RTCPeerConnection>,
    connected: Notify,
}
impl RtcConnection {
    pub async fn new(send_ws_message: Sender<SignalingMessage>) -> Arc<Self> {
        let mut media_engine = MediaEngine::default();
        media_engine
            .register_default_codecs()
            .expect("register_default_codecs");

        let mut registry = Registry::new();
        registry = register_default_interceptors(registry, &mut media_engine)
            .expect("register_default_interceptor");

        let api = APIBuilder::new()
            .with_media_engine(media_engine)
            .with_interceptor_registry(registry)
            .build();

        let config = RTCConfiguration {
            ..Default::default()
        };

        let peer = api
            .new_peer_connection(config)
            .await
            .expect("new peer connection");

        let this = Arc::new(Self {
            send_ws_message,
            making_offer: Default::default(),
            is_setting_remote_answer: Default::default(),
            peer: Arc::new(peer),
            connected: Notify::new(),
        });

        this.peer.on_negotiation_needed(Box::new({
            let this = this.clone();

            move || {
                let this = this.clone();

                Box::pin(async move {
                    this.on_negotiation_needed().await;
                })
            }
        }));

        this.peer.on_ice_candidate(Box::new({
            let this = this.clone();

            move |candidate| {
                let this = this.clone();

                Box::pin(async move {
                    this.on_ice_candidate(candidate).await;
                })
            }
        }));

        // Video track
        let track = Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability {
                mime_type: CODEC.to_string(),
                ..Default::default()
            },
            "video".to_string(),
            "stream".to_string(),
        ));

        let rtp_sender = this.peer.add_track(track.clone()).await.expect("add track");

        // Read incoming RTCP packets
        // Before these packets are returned they are processed by interceptors. For things
        // like NACK this needs to be called.
        spawn(async move {
            let mut rtcp_buf = vec![0u8; 1500];
            while let Ok((_, _)) = rtp_sender.read(&mut rtcp_buf).await {}
        });

        let file = fs::read("./samples/video.h264").await.expect("read file");
        let reader = Cursor::new(file);

        match CODEC {
            MIME_TYPE_H264 => {
                let this = this.clone();

                spawn(async move {
                    let mut h264 = H264Reader::new(reader, 1_000_000);

                    this.connected.notified().await;
                    loop {
                        let nal = h264.next_nal().expect("next nal");

                        track
                            .write_sample(&Sample {
                                data: nal.data.freeze(),
                                duration: Duration::from_secs(1),
                                ..Default::default()
                            })
                            .await
                            .expect("write sample");
                    }
                });
            }
            MIME_TYPE_HEVC => {
                todo!();
            }
            _ => panic!("unable to play codec {CODEC}"),
        }

        this.peer.on_peer_connection_state_change(Box::new({
            let this = this.clone();

            move |state| {
                let this = this.clone();

                Box::pin(async move {
                    this.on_connection_stage_change(state).await;
                })
            }
        }));

        this
    }

    async fn on_negotiation_needed(&self) {
        self.making_offer.store(true, Ordering::Release);

        let offer = self.peer.create_offer(None).await.expect("create offer");

        self.peer
            .set_local_description(offer.clone())
            .await
            .expect("set local description");

        self.send_ws_message
            .send(SignalingMessage::Description(offer))
            .await
            .expect("send description");

        self.making_offer.store(false, Ordering::Release);
    }

    async fn on_ice_candidate(&self, candidate: Option<RTCIceCandidate>) {
        let Some(candidate) = candidate else {
            return;
        };

        let candidate = candidate.to_json().expect("candidate to json");

        self.send_ws_message
            .send(SignalingMessage::IceCandidate(candidate))
            .await
            .expect("send ice candidate");
    }

    pub async fn on_ws_message(&self, message: SignalingMessage) {
        match message {
            SignalingMessage::IceCandidate(ice_candidate) => {
                self.peer
                    .add_ice_candidate(ice_candidate)
                    .await
                    .expect("add ice candidate");
            }
            SignalingMessage::Description(description) => {
                let ready_for_offer = {
                    !self.making_offer.load(Ordering::Acquire)
                        && (self.peer.signaling_state() == RTCSignalingState::Stable
                            || self.is_setting_remote_answer.load(Ordering::Acquire))
                };
                let offer_collision = description.sdp_type == RTCSdpType::Offer && ready_for_offer;

                if offer_collision {
                    return;
                }

                self.is_setting_remote_answer.store(true, Ordering::Release);

                self.peer
                    .set_remote_description(description.clone())
                    .await
                    .expect("set remote description");

                self.is_setting_remote_answer
                    .store(false, Ordering::Release);

                if description.sdp_type == RTCSdpType::Offer {
                    let answer = self.peer.create_answer(None).await.expect("create answer");

                    self.peer
                        .set_local_description(answer.clone())
                        .await
                        .expect("set local description");

                    self.send_ws_message
                        .send(SignalingMessage::Description(answer))
                        .await
                        .expect("send description");
                }
            }
        }
    }

    async fn on_connection_stage_change(&self, state: RTCPeerConnectionState) {
        if state == RTCPeerConnectionState::Connected {
            self.connected.notify_waiters();
        }
    }
}
