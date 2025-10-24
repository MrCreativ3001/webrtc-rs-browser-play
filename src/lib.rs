use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use actix_files::Files;
use actix_web::{
    App, Error, HttpRequest, HttpResponse, HttpServer,
    rt::spawn,
    web::{self, Payload},
};
use actix_ws::Message;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{Sender, channel};
use webrtc::{
    api::{
        APIBuilder,
        interceptor_registry::register_default_interceptors,
        media_engine::{MIME_TYPE_H264, MIME_TYPE_HEVC, MediaEngine},
        setting_engine::SettingEngine,
    },
    ice::udp_network::{EphemeralUDP, UDPNetwork},
    ice_transport::{
        ice_candidate::{RTCIceCandidate, RTCIceCandidateInit},
        ice_candidate_type::RTCIceCandidateType,
    },
    interceptor::registry::Registry,
    peer_connection::{
        RTCPeerConnection,
        configuration::RTCConfiguration,
        peer_connection_state::RTCPeerConnectionState,
        sdp::{sdp_type::RTCSdpType, session_description::RTCSessionDescription},
        signaling_state::RTCSignalingState,
    },
};

pub const IP: &str = "0.0.0.0";
pub const PORT: u16 = 8000;

pub const CODEC: &str = MIME_TYPE_H264;
pub const FPS: f64 = 60.0;

pub mod video;

pub trait RtcConnection: Default {
    fn init(
        &mut self,
        media_engine: &mut MediaEngine,
        registry: &mut Registry,
    ) -> impl Future<Output = RTCConfiguration> + Send;

    fn init_connection(&self, connection: &RTCPeerConnection) -> impl Future<Output = ()> + Send;

    fn on_connection_state_change(
        &self,
        state: RTCPeerConnectionState,
    ) -> impl Future<Output = ()> + Send {
        let _ = state;

        async move {}
    }
}

pub async fn main<Impl>() -> std::io::Result<()>
where
    Impl: RtcConnection + Send + Sync + 'static,
{
    HttpServer::new(|| {
        App::new()
            .service(web::resource("/signaling").get(signaling_ws::<Impl>))
            .service(Files::new("/", "static").index_file("index.html"))
    })
    .bind((IP, PORT))?
    .run()
    .await
}

async fn signaling_ws<Impl>(request: HttpRequest, payload: Payload) -> Result<HttpResponse, Error>
where
    Impl: RtcConnection + Send + Sync + 'static,
{
    println!("got signaling client");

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

        let peer = RawRtcConnection::<Impl>::new(sender).await;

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

struct RawRtcConnection<ConnectionImpl> {
    send_ws_message: Sender<SignalingMessage>,
    making_offer: AtomicBool,
    is_setting_remote_answer: AtomicBool,
    peer: Arc<RTCPeerConnection>,
    imp: ConnectionImpl,
}
impl<Impl> RawRtcConnection<Impl>
where
    Impl: RtcConnection + Send + Sync + 'static,
{
    pub async fn new(send_ws_message: Sender<SignalingMessage>) -> Arc<Self> {
        let mut imp = Impl::default();

        let mut media_engine = MediaEngine::default();

        let mut registry = Registry::new();
        registry = register_default_interceptors(registry, &mut media_engine)
            .expect("register_default_interceptor");

        let config = imp.init(&mut media_engine, &mut registry).await;

        let mut settings = SettingEngine::default();
        settings.set_udp_network(UDPNetwork::Ephemeral(
            EphemeralUDP::new(40000, 40100).unwrap(),
        ));
        settings.set_nat_1to1_ips(vec!["127.0.0.1".to_string()], RTCIceCandidateType::Host);

        let api = APIBuilder::new()
            .with_media_engine(media_engine)
            .with_interceptor_registry(registry)
            .with_setting_engine(settings)
            .build();

        let peer = api
            .new_peer_connection(config)
            .await
            .expect("new peer connection");

        let this = Arc::new(Self {
            send_ws_message,
            making_offer: Default::default(),
            is_setting_remote_answer: Default::default(),
            peer: Arc::new(peer),
            imp,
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

        this.peer.on_peer_connection_state_change(Box::new({
            let this = this.clone();

            move |state| {
                let this = this.clone();

                Box::pin(async move {
                    this.on_connection_state_change(state).await;
                })
            }
        }));

        this.imp.init_connection(&this.peer).await;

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

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        self.imp.on_connection_state_change(state).await;
    }
}

pub fn file_name(mime_type: &str) -> Option<String> {
    match mime_type {
        MIME_TYPE_H264 => Some("./samples/video.h264".to_string()),
        MIME_TYPE_HEVC => Some("./samples/video.h265".to_string()),
        _ => None,
    }
}
