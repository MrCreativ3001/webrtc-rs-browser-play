
/** @type {WebSocket} */
let ws
/** @type {RTCPeerConnection} */
let peer

/** @type {HTMLVideoElement} */
const video = document.getElementById("video")

async function onWsOpen(event) {
    console.info("Ws Open", event)

    peer = new RTCPeerConnection()
    setPeerCallbacks()
}
/**
 * @param {MessageEvent} event 
 */
async function onWsMessage(event) {
    if (typeof event.data !== "string") {
        return
    }

    const signaling = JSON.parse(event.data)
    console.info("Received Ws Message", signaling)

    if ("iceCandidate" in signaling) {
        peer.addIceCandidate(signaling.iceCandidate)
    } else if ("description" in signaling) {
        if (signaling.description.type == "offer") {
            await peer.setRemoteDescription(signaling.description)

            await peer.setLocalDescription()

            sendWsMessage(JSON.stringify({
                description: peer.localDescription.toJSON()
            }))
        }
    }
}
/**
 * @param {string} message 
 */
function sendWsMessage(message) {
    console.info("Send Ws Message", message)
    ws.send(message)
}
async function onWsError(event) {
    console.info("Ws Error", event)
}
async function onWsClose(event) {
    console.info("Ws Close", event)
}

async function onPeerConnectionStateChange(event) {
    console.info("Peer Connection State Change", event)
}
async function onPeerIceConnectionStateChange(event) {
    console.info("Peer Ice Connection State Change", event)
}

async function onPeerNegotiationNeeded() {
    await peer.setLocalDescription()

    sendWsMessage(JSON.stringify({
        description: peer.localDescription.toJSON()
    }))
}
/**
 * @param {RTCPeerConnectionIceEvent} event 
 */
async function onPeerIceCandidate(event) {
    if (event.iceCandidate) {
        ws.send(JSON.stringify({
            description: event.iceCandidate
        }))
    }
}

async function onPeerDataChannel(event) {
    console.info("Peer Data Channel", event)
}

/**
 * @param {TrackEvent} event 
 */
async function onPeerTrack(event) {
    console.info("Peer Track", event)

    video.srcObject = event.streams[0]
}

// Start the program
ws = new WebSocket("/signaling")
setWsCallbacks()

function setWsCallbacks() {
    ws.onopen = onWsOpen
    ws.onmessage = onWsMessage
    ws.onerror = onWsError
    ws.close = onWsClose
}
function setPeerCallbacks() {
    peer.onconnectionstatechange = onPeerConnectionStateChange
    peer.oniceconnectionstatechange = onPeerIceConnectionStateChange

    peer.onnegotiationneeded = onPeerNegotiationNeeded
    peer.onicecandidate = onPeerIceCandidate

    peer.ondatachannel = onPeerDataChannel
    peer.ontrack = onPeerTrack
}