// A conversation over the JSON routes and Reverb, for consumer-test.sh. Users
// 1 and 2 are in a direct conversation, and 1, 2 and 3 in a group.
const [base, reverb, key] = process.argv.slice(2);
let failed = false;

function expect(what, passed, seen) {
    console.log(passed ? 'ok    ' : 'FAILED', what, passed ? '' : JSON.stringify(seen));
    failed ||= !passed;
}

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

class Browser {
    cookies = {};

    async request(method, path, body) {
        const headers = {
            Accept: 'application/json',
            Origin: base,
            Cookie: Object.entries(this.cookies).map((pair) => pair.join('=')).join('; '),
        };
        if (this.cookies['XSRF-TOKEN']) headers['X-XSRF-TOKEN'] = decodeURIComponent(this.cookies['XSRF-TOKEN']);
        if (body) headers['Content-Type'] = 'application/json';
        const response = await fetch(base + path, {
            method,
            headers,
            body: body && JSON.stringify(body),
            redirect: 'manual',
        });
        for (const cookie of response.headers.getSetCookie()) {
            const [pair] = cookie.split(';');
            this.cookies[pair.slice(0, pair.indexOf('='))] = pair.slice(pair.indexOf('=') + 1);
        }
        const text = await response.text();
        try {
            return { status: response.status, body: JSON.parse(text) };
        } catch {
            return { status: response.status, body: text.slice(0, 200) };
        }
    }

    async listen(channel) {
        const socket = new WebSocket(`${reverb}/app/${key}?protocol=7&client=js&version=8`);
        const events = [];
        const id = await new Promise((resolve, reject) => {
            socket.onerror = reject;
            socket.onmessage = ({ data }) => {
                const event = JSON.parse(data);
                events.push(event);
                if (event.event === 'pusher:connection_established') resolve(JSON.parse(event.data).socket_id);
            };
        });
        const allowed = await this.request('POST', '/broadcasting/auth', { socket_id: id, channel_name: channel });
        if (allowed.status === 200) {
            socket.send(JSON.stringify({ event: 'pusher:subscribe', data: { channel, ...allowed.body } }));
        }
        await pause(500);
        return {
            status: allowed.status,
            subscribed: events.some((event) => event.event.endsWith('subscription_succeeded')),
            heard: (text) => events.some((event) => JSON.stringify(event).includes(text)),
            events,
        };
    }
}

const channel = ({ id, channel_version }) => `private-chat.conversations.${id}.${channel_version}`;

const guest = await new Browser().request('GET', '/api/chat/conversations');
expect('a guest is refused', [302, 401].includes(guest.status), guest);

const [alice, bob, carol] = [new Browser(), new Browser(), new Browser()];
for (const [index, person] of [alice, bob, carol].entries()) await person.request('GET', `/sign-in/${index + 1}`);

const inbox = await alice.request('GET', '/api/chat/conversations');
const conversations = (inbox.body.data ?? inbox.body).map((entry) => entry.conversation);
const group = conversations.find((conversation) => conversation.name === 'Launch team');
const direct = conversations.find((conversation) => conversation.name !== 'Launch team');
expect('the inbox lists both conversations', group && direct, inbox);

const messages = (conversation) => `/api/chat/conversations/${conversation.id}/messages`;
const outsider = await carol.request('GET', messages(direct));
expect('an outsider gets a 404', outsider.status === 404, outsider);

const listening = await bob.listen(channel(direct));
expect('a member may listen', listening.subscribed, listening);
const eavesdropper = await carol.listen(channel(direct));
expect('an outsider may not', eavesdropper.status === 403, eavesdropper);

const sent = await alice.request('POST', messages(direct), { body: 'Sent over HTTP' });
expect('a message is sent', sent.status === 201, sent);
await pause(1000);
expect('the other member hears it live', listening.heard('Sent over HTTP'), listening.events);
const read = await bob.request('GET', messages(direct));
expect('and can load it', JSON.stringify(read.body).includes('Sent over HTTP'), read);

const leaving = await carol.listen(channel(group));
expect('a group member may listen', leaving.subscribed, leaving);
await carol.request('DELETE', `/api/chat/conversations/${group.id}/participants/3`);
const moved = await alice.request('GET', `/api/chat/conversations/${group.id}`);
const now = moved.body.conversation ?? moved.body;
const staying = await bob.listen(channel(now));
expect('those who stay may listen on', staying.subscribed, staying);
const back = await carol.listen(channel(now));
expect('someone who left may not', back.status === 403, back);
await alice.request('POST', messages(group), { body: 'After Carol left' });
await pause(1000);
expect('those who stay hear what follows', staying.heard('After Carol left'), staying.events);
expect('someone who left hears nothing', !leaving.heard('After Carol left'), leaving.events);

process.exit(failed ? 1 : 0);
