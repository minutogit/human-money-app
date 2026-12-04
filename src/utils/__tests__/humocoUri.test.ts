import { describe, it, expect } from 'vitest';
import { Buffer } from 'node:buffer';
import type { TFunction } from 'i18next';
import {
  buildContactUri,
  parseContactCard,
  buildPaymentRequestUri,
  buildPaymentRequestText,
  extractHumocoDeepLink,
  getUnsupportedPaymentRequestVersion,
  parsePaymentRequest,
  parseCardUri,
  parseHumocoInput,
  normalizeUserIdInput,
  normalizeSyncUrlInput,
  buildSyncShareUri,
  parseSyncUri,
  extractCardPayload,
  isValidUserIdFormat,
} from '../humocoUri';
import { formatShortSyncUrl, isSyncListJsonUrl } from '../syncUrl';

describe('humocoUri Utilities', () => {
  const sampleDid = 'did:key:z6MkuT52y5aBqB9R5e6v18c8P4h5M8Z7v';
  const sampleSai = 'alice:work@did:key:z6MkuT52y5aBqB9R5e6v18c8P4h5M8Z7v';

  describe('buildContactUri', () => {
    it('outputs a compact humoco://contact URI encoding parentheses safely', () => {
      const text = buildContactUri({
        did: sampleDid,
        name: 'Alice (Workshop)',
        syncUrls: ['https://sync1.example.org/sync.php', 'https://sync2.example.org/sync.php'],
      });
      expect(text).not.toContain('\n');
      expect(text).not.toContain('(');
      expect(text).not.toContain(')');
      expect(text).toBe(
        `humoco://contact?did=${encodeURIComponent(sampleDid)}&name=Alice%20%28Workshop%29&sync=sync1.example.org&sync=sync2.example.org`
      );
    });

    it('outputs a compact humoco://contact URI without name', () => {
      const text = buildContactUri({ did: sampleDid });
      expect(text).toBe(`humoco://contact?did=${encodeURIComponent(sampleDid)}`);
    });
  });

  describe('parseContactCard', () => {
    it('parses humoco://contact embedded in multiline text with sync parameters', () => {
      const email = `
        Hallo Basti!
        Hier ist meine Kontaktkarte für Human Money:
        
        humoco://contact?did=${encodeURIComponent(sampleDid)}&name=${encodeURIComponent('Dr. René Schäfer')}&sync=${encodeURIComponent('https://node1.humoco.org/sync.php')}&sync=${encodeURIComponent('https://node2.humoco.org/sync.php')}
        
        Bitte füge mich hinzu!
        Viele Grüße, René
      `;

      const result = parseContactCard(email);
      expect(result).not.toBeNull();
      expect(result?.did).toBe(sampleDid);
      expect(result?.name).toBe('Dr. René Schäfer');
      expect(result?.syncUrls).toEqual([
        'https://node1.humoco.org/sync.php',
        'https://node2.humoco.org/sync.php',
      ]);
    });

    it('parses humoco://contact without name and without sync', () => {
      const raw = `Check this: humoco://contact?did=${encodeURIComponent(sampleDid)}`;
      const result = parseContactCard(raw);
      expect(result).toEqual({ did: sampleDid, name: undefined, syncUrls: undefined });
    });

    it('limits parsed sync URLs to maximum 3 and filters non-http(s)', () => {
      const raw = `humoco://contact?did=${encodeURIComponent(sampleDid)}&sync=ftp://bad.com&sync=sync1.org&sync=http://127.0.0.1:8080&sync=sync3.org&sync=sync4.org`;
      const result = parseContactCard(raw);
      expect(result?.syncUrls).toEqual([
        'https://sync1.org/sync.php',
        'http://127.0.0.1:8080/sync.php',
        'https://sync3.org/sync.php',
      ]);

      const uri = buildContactUri({
        did: sampleDid,
        syncUrls: [
          'https://s1.example/sync.php',
          'https://s2.example/sync.php',
          'https://s3.example/sync.php',
          'https://s4.example/sync.php',
        ],
      });
      expect(parseContactCard(uri)?.syncUrls).toEqual([
        'https://s1.example/sync.php',
        'https://s2.example/sync.php',
        'https://s3.example/sync.php',
      ]);
    });

    it('parses a standalone did:key string with surrounding whitespace', () => {
      const raw = `   \n  ${sampleDid}  \t `;
      const result = parseContactCard(raw);
      expect(result).toEqual({ did: sampleDid });
    });

    it('parses a standalone SAI did string', () => {
      const raw = ` ${sampleSai} `;
      const result = parseContactCard(raw);
      expect(result).toEqual({ did: sampleSai });
    });

    it('extracts embedded did:key or SAI did from chat message with surrounding text', () => {
      const chatText = `Hi! Here is my ID:\n"${sampleDid}"\nSee you tomorrow!`;
      expect(parseContactCard(chatText)).toEqual({ did: sampleDid });

      const saiChatText = `My work account is ${sampleSai} thanks!`;
      expect(parseContactCard(saiChatText)).toEqual({ did: sampleSai });
    });

    it('strips surrounding quotes/backticks on standalone IDs and rejects malformed subaccount prefixes instead of falling back to root DID', () => {
      expect(parseContactCard(`"kasse:7x9@${sampleDid}"`)).toEqual({
        did: `kasse:7x9@${sampleDid}`,
      });
      expect(parseContactCard(`Bitte zahle an \`kasse:7x9@${sampleDid}\``)).toEqual({
        did: `kasse:7x9@${sampleDid}`,
      });
      expect(parseContactCard(`Bitte zahle an kasse@${sampleDid}`)).toBeNull();
      expect(parseContactCard(`kasse:7x9@\n${sampleDid}`)).toEqual({
        did: `kasse:7x9@${sampleDid}`,
      });
      expect(parseContactCard(`kasse:7x9@ \r\n  ${sampleDid}`)).toEqual({
        did: `kasse:7x9@${sampleDid}`,
      });
      expect(parseContactCard(`kasse@\n${sampleDid}`)).toBeNull();
      expect(parseContactCard(`kasse:7x9@ ${sampleDid}`)).toBeNull();
      expect(parseContactCard(`Bitte zahle an kasse:7x9@\n${sampleDid} danke`)).toEqual({
        did: `kasse:7x9@${sampleDid}`,
      });
      expect(parseContactCard(`Bitte zahle an bad@\n${sampleDid}`)).toBeNull();
      expect(parseContactCard(`Bitte zahle an kasse:7x9@ ${sampleDid}`)).toBeNull();
      expect(parseContactCard(`"${sampleDid}"`)).toEqual({ did: sampleDid });
    });

    it('returns null for arbitrary text or invalid did', () => {
      expect(parseContactCard('')).toBeNull();
      expect(parseContactCard('random chatter without any did')).toBeNull();
      expect(parseContactCard('humoco://contact?did=not-a-did')).toBeNull();
      expect(parseContactCard('https://example.com/not-did')).toBeNull();
    });
  });

  describe('buildPaymentRequestText', () => {
    it('builds a complete payment request with all fields', () => {
      const text = buildPaymentRequestText({
        to: sampleDid,
        name: 'Biogarten Imkerei',
        standardUuid: 'std-minuto-001',
        standardName: 'Minuto',
        unit: 'Minuten',
        amount: '15.5',
        note: '2 Gläser Honig & Propolis',
        isTest: true,
      });

      expect(text).toContain('Human Money Zahlungsanforderung:');
      expect(text).toContain(`Empfänger: Biogarten Imkerei (${sampleDid})`);
      expect(text).toContain('Betrag: 15.5 Minuten');
      expect(text).toContain('Verwendungszweck: 2 Gläser Honig & Propolis');
      expect(text).toContain('humoco://pay?');
      expect(text).toContain(`to=${encodeURIComponent(sampleDid)}`);
      expect(text).toContain(`name=${encodeURIComponent('Biogarten Imkerei')}`);
      expect(text).toContain('amount=15.5');
      expect(text).toContain('unit=Minuten');
      expect(text).toContain('std=std-minuto-001');
      expect(text).toContain('stdName=Minuto');
      expect(text).toContain(`note=${encodeURIComponent('2 Gläser Honig & Propolis')}`);
      expect(text).toContain('test=true');
    });

    it('builds a minimal payment request', () => {
      const text = buildPaymentRequestText({
        to: sampleDid,
      });

      expect(text).toContain('Human Money Zahlungsanforderung:');
      expect(text).toContain(`Empfänger: ${sampleDid}`);
      expect(text).not.toContain('Betrag:');
      expect(text).not.toContain('Verwendungszweck:');
      expect(text).toContain(`humoco://pay?to=${encodeURIComponent(sampleDid)}`);
    });
  });

  describe('parsePaymentRequest', () => {
    it('extracts payment request from multiline chat message with umlauts', () => {
      const chatMessage = `
        Hi Alice,
        bitte überweise mir die 15 Minuto für den Honig:
        humoco://pay?to=${encodeURIComponent(sampleDid)}&name=${encodeURIComponent('Bob Imker')}&amount=15&unit=Minuto&std=minuto-uuid&note=${encodeURIComponent('2 Gläser Sommerblüte')}&test=true
        Danke dir!
      `;

      const result = parsePaymentRequest(chatMessage);
      expect(result).not.toBeNull();
      expect(result?.to).toBe(sampleDid);
      expect(result?.name).toBe('Bob Imker');
      expect(result?.amount).toBe('15');
      expect(result?.unit).toBe('Minuto');
      expect(result?.standardUuid).toBe('minuto-uuid');
      expect(result?.note).toBe('2 Gläser Sommerblüte');
      expect(result?.isTest).toBe(true);
    });

    it('ignores non-canonical legacy parameter names standardUuid and notes under zero-compat', () => {
      const raw = `humoco://pay?to=${encodeURIComponent(sampleDid)}&standardUuid=custom-std&notes=Miete%20Werkstatt&isTest=true`;
      const result = parsePaymentRequest(raw);
      expect(result).toEqual({
        to: sampleDid,
        name: undefined,
        standardUuid: undefined,
        standardName: undefined,
        unit: undefined,
        amount: undefined,
        note: undefined,
        isTest: undefined,
        geo: undefined,
      });
    });

    it('emits &geo= only when valid canonical circles exist and filters invalid/legacy/excess entries on parse', () => {
      const uriWithGeo = buildPaymentRequestUri({
        to: sampleDid,
        amount: '10',
        unit: 'Minuto',
        geo: ['51.11:10.93:5', 'u33dc', '51.11:10.93:5', '52.52:13.4:20', '48.14:11.58:80', '50.11:8.68:300'],
      });
      expect(uriWithGeo).toContain('&geo=51.11%3A10.93%3A5%2C52.52%3A13.4%3A20%2C48.14%3A11.58%3A80');
      expect(uriWithGeo).not.toContain('u33dc');

      const parsed = parsePaymentRequest(uriWithGeo);
      expect(parsed?.geo).toEqual(['51.11:10.93:5', '52.52:13.4:20', '48.14:11.58:80']);

      const uriNoGeo = buildPaymentRequestUri({
        to: sampleDid,
        amount: '10',
        unit: 'Minuto',
        geo: [],
      });
      expect(uriNoGeo).not.toContain('geo=');
      expect(parsePaymentRequest(`humoco://pay?to=${encodeURIComponent(sampleDid)}&geo=bad!,u0t8`)?.geo).toBeUndefined();
    });

    it('returns null if to is missing or not a did', () => {
      expect(parsePaymentRequest('humoco://pay?amount=50')).toBeNull();
      expect(parsePaymentRequest('humoco://pay?to=invalid-recipient&amount=50')).toBeNull();
      expect(parsePaymentRequest('Just text without uri')).toBeNull();
    });

    it('rejects unsupported future v= versions and v=0 while preserving v=1 and omitted v', () => {
      const v2Uri = `humoco://pay?to=${encodeURIComponent(sampleDid)}&amount=10&unit=Minuto&v=2`;
      expect(getUnsupportedPaymentRequestVersion(v2Uri)).toBe(2);
      expect(parsePaymentRequest(v2Uri)).toBeNull();

      const v0Uri = `humoco://pay?to=${encodeURIComponent(sampleDid)}&amount=10&unit=Minuto&v=0`;
      expect(getUnsupportedPaymentRequestVersion(v0Uri)).toBeNull();
      expect(parsePaymentRequest(v0Uri)).toBeNull();

      const v1Uri = `humoco://pay?to=${encodeURIComponent(sampleDid)}&amount=10&unit=Minuto&v=1`;
      expect(getUnsupportedPaymentRequestVersion(v1Uri)).toBeNull();
      expect(parsePaymentRequest(v1Uri)?.amount).toBe('10');
    });
  });

  describe('parseCardUri', () => {
    const sampleEnvelopeJson = JSON.stringify({
      card_wire: 'eyJhbGciOiJFZERTQSIsInR5cCI6ImhtYy1jYXJkK2p3dCJ9.payload.sig',
      hops: 1,
    });
    // encode in base64
    const sampleB64 = Buffer.from(sampleEnvelopeJson, 'utf8').toString('base64');

    it('parses a humoco://card URI and decodes envelope JSON', () => {
      const uri = `humoco://card?env=${sampleB64}`;
      const result = parseCardUri(uri);
      expect(result).not.toBeNull();
      expect(result?.envBase64).toBe(sampleB64);
      expect(result?.envelopeJson).toBe(sampleEnvelopeJson);
    });

    it('unwraps line-wrapped humoco:// URIs from email clients', () => {
      const fullUri = `humoco://contact?did=${encodeURIComponent(sampleDid)}&name=Alice%20%28Shop%29`;
      const wrapped = `${fullUri.slice(0, 32)}\n${fullUri.slice(32, 58)}\n  ${fullUri.slice(58)}`;
      const result = parseContactCard(wrapped);
      expect(result).toEqual({
        did: sampleDid,
        name: 'Alice (Shop)',
        syncUrls: undefined,
      });
    });

    it('parses humoco://card embedded in chat or email text', () => {
      const message = `
        Hey check out my contact card:
        humoco://card?env=${sampleB64}
        See you on the marketplace!
      `;
      const result = parseCardUri(message);
      expect(result).not.toBeNull();
      expect(result?.envBase64).toBe(sampleB64);
      expect(result?.envelopeJson).toBe(sampleEnvelopeJson);
    });

    it('returns null for empty or invalid card URI', () => {
      expect(parseCardUri('')).toBeNull();
      expect(parseCardUri('humoco://card')).toBeNull();
      expect(parseCardUri('humoco://card?other=param')).toBeNull();
      expect(parseCardUri('https://example.com/card?env=123')).toBeNull();
    });

    it('handles trailing punctuation, case-insensitive schemes, and German comma decimals in chat paste', () => {
      const contactRes = parseContactCard(`Bitte nimm (HUMOCO://CONTACT?did=${encodeURIComponent(sampleDid)}).`);
      expect(contactRes?.did).toBe(sampleDid);

      const payRes = parsePaymentRequest(
        `Überweise bitte an HUMOCO://PAY?to=${encodeURIComponent(sampleDid)}&amount=15,50.`
      );
      expect(payRes?.to).toBe(sampleDid);
      expect(payRes?.amount).toBe('15.50');

      const cardRes = parseCardUri(`Meine Karte: humoco://card?env=${sampleB64}!`);
      expect(cardRes?.envBase64).toBe(sampleB64);
    });

    it('does not append trailing prose greetings like Danke! to multiline humoco URIs', () => {
      const chatText = [
        `humoco://pay?to=${encodeURIComponent(sampleDid)}&amount=25`,
        'Danke!',
      ].join('\n');
      const parsed = parsePaymentRequest(chatText);
      expect(parsed?.to).toBe(sampleDid);
      expect(parsed?.amount).toBe('25');

      const cardText = [
        `humoco://card?env=${sampleB64}`,
        'Danke!',
      ].join('\n');
      const parsedCard = parseCardUri(cardText);
      expect(parsedCard?.envBase64).toBe(sampleB64);
    });
  });

  describe('centralized normalizer & validators', () => {
    const toBase64Url = (obj: unknown) =>
      Buffer.from(JSON.stringify(obj), 'utf8')
        .toString('base64')
        .replace(/\+/g, '-')
        .replace(/\//g, '_')
        .replace(/=+$/, '');

    it('isValidUserIdFormat accepts valid DIDs and SAIs and rejects malformed inputs', () => {
      expect(isValidUserIdFormat(sampleDid)).toBe(true);
      expect(isValidUserIdFormat(sampleSai)).toBe(true);
      expect(isValidUserIdFormat('kasse:7x9@did:key:z6MkuT52y5aBqB9R5e6v18c8P4h5M8Z7v')).toBe(true);

      expect(isValidUserIdFormat('')).toBe(false);
      expect(isValidUserIdFormat('did:key:short')).toBe(false);
      expect(isValidUserIdFormat(`kasse@${sampleDid}`)).toBe(false);
      expect(isValidUserIdFormat(`alice:work@did:key: z6MkuT52y5aBqB9R5e6v18c8P4h5M8Z7v`)).toBe(false);
    });

    it('extractHumocoDeepLink unwraps hard line breaks and strips trailing punctuation', () => {
      const wrapped = `Hier mein Link:\nhumoco://contact?did=${encodeURIComponent(sampleDid)}\n&name=Alice.`;
      expect(extractHumocoDeepLink(wrapped)).toBe(
        `humoco://contact?did=${encodeURIComponent(sampleDid)}&name=Alice`
      );
      expect(extractHumocoDeepLink('no humoco scheme here')).toBeNull();
      expect(extractHumocoDeepLink(null)).toBeNull();
    });

    it('extractCardPayload extracts card URIs and JSON envelopes while rejecting arbitrary HTTP env links', () => {
      const envJson = JSON.stringify({ card_wire: 'hdr.payload.sig', did: sampleDid });
      const envB64Url = toBase64Url(JSON.parse(envJson));
      const multilineUri = `Bitte öffnen:\nhumoco://card?env=${envB64Url.slice(0, 20)}\n${envB64Url.slice(20)}!`;
      expect(extractCardPayload(multilineUri)).toBe(`humoco://card?env=${envB64Url}`);

      const wrappedJson = `Kontaktkarte:\n${envJson}\nDanke!`;
      expect(extractCardPayload(wrappedJson)).toBe(envJson);

      expect(extractCardPayload('https://example.com/card?env=123')).toBeNull();
    });

    it('parseHumocoInput discriminates payment, card, contact, and embedded DID inputs', () => {
      const payUri = `humoco://pay?to=${encodeURIComponent(sampleDid)}&amount=12.50&note=Honig`;
      const payRes = parseHumocoInput(`Bitte zahlen: ${payUri}`);
      expect(payRes).toEqual({
        kind: 'payment',
        uri: payUri,
        payment: {
          to: sampleDid,
          name: undefined,
          standardUuid: undefined,
          standardName: undefined,
          unit: undefined,
          amount: '12.50',
          note: 'Honig',
          isTest: undefined,
        },
      });

      const contactRes = parseHumocoInput(`humoco://contact?did=${encodeURIComponent(sampleDid)}&name=Alice`);
      expect(contactRes).toEqual({
        kind: 'contact',
        contact: {
          did: sampleDid,
          name: 'Alice',
          syncUrls: undefined,
        },
      });

      const didRes = parseHumocoInput(`Meine ID im Chat lautet "${sampleSai}", bitte melden.`);
      expect(didRes).toEqual({ kind: 'did', did: sampleSai });

      const header = toBase64Url({ alg: 'EdDSA' });
      const payload = toBase64Url({ did: sampleDid });
      const cardJson = JSON.stringify({ card_wire: `${header}.${payload}.sig` });
      const cardB64 = toBase64Url(JSON.parse(cardJson));
      const cardUriRes = parseHumocoInput(`humoco://card?env=${cardB64}`);
      expect(cardUriRes).toEqual({
        kind: 'card',
        payload: `humoco://card?env=${cardB64}`,
        card: {
          envBase64: cardB64,
          envelopeJson: cardJson,
        },
      });
      expect('did' in (cardUriRes as object)).toBe(false);

      const cardJsonRes = parseHumocoInput(cardJson);
      expect(cardJsonRes).toEqual({
        kind: 'card',
        payload: cardJson,
        card: {
          envBase64: '',
          envelopeJson: cardJson,
        },
      });
      expect('did' in (cardJsonRes as object)).toBe(false);

      expect(parseHumocoInput('plain text without humoco uri')).toBeNull();
      expect(parseHumocoInput(`invalid@${sampleDid}`)).toBeNull();
      expect(parseHumocoInput(`humoco://pay?to=${encodeURIComponent(sampleDid)}&amount=10&v=2`)).toBeNull();
      expect(parseHumocoInput(`humoco://pay?to=${encodeURIComponent(sampleDid)}&amount=10&v=0`)).toBeNull();
      expect(parseHumocoInput(`humoco://pay?to=${encodeURIComponent(sampleDid)}&amount=10&v=1`)?.kind).toBe('payment');
    });

    it('normalizeUserIdInput extracts canonical user IDs and leaves signed card envelopes to backend verification', () => {
      const header = toBase64Url({ alg: 'EdDSA' });
      const payload = toBase64Url({ did: sampleDid });
      const cardJson = JSON.stringify({ card_wire: `${header}.${payload}.sig` });
      const cardB64 = toBase64Url(JSON.parse(cardJson));

      expect(normalizeUserIdInput(`humoco://pay?to=${encodeURIComponent(sampleDid)}&amount=5`)).toBe(sampleDid);
      expect(normalizeUserIdInput(`humoco://contact?did=${encodeURIComponent(sampleSai)}`)).toBe(sampleSai);
      expect(normalizeUserIdInput(`humoco://card?env=${cardB64}`)).toBeNull();
      expect(normalizeUserIdInput(cardJson)).toBeNull();
      expect(normalizeUserIdInput(`Sende an ${sampleDid}!`)).toBe(sampleDid);
      expect(normalizeUserIdInput(`kasse@${sampleDid}`)).toBeNull();
    });

    it('handles typographic quotes, backticks, @ line breaks, and case-insensitive did:key prefixes while preserving Base58 case', () => {
      const mixedCaseDid = `DID:KEY:z6MkuT52y5aBqB9R5e6v18c8P4h5M8Z7v`;
      expect(parseContactCard(`„${sampleDid}“`)).toEqual({ did: sampleDid });
      expect(parseContactCard(`«${sampleSai}»`)).toEqual({ did: sampleSai });
      expect(parseContactCard(`\`${mixedCaseDid}\``)).toEqual({ did: sampleDid });
      expect(parseContactCard(`Bitte zahlen an ALICE:3K4@DID:KEY:z6MkuT52y5aBqB9R5e6v18c8P4h5M8Z7v!`)).toEqual({
        did: 'alice:3K4@did:key:z6MkuT52y5aBqB9R5e6v18c8P4h5M8Z7v',
      });

      const wrappedPay = `Bitte überweise:\nhumoco://pay?to=alice:work\n@did:key:z6MkuT52y5aBqB9R5e6v18c8P4h5M8Z7v&amount=10`;
      const payParsed = parsePaymentRequest(wrappedPay);
      expect(payParsed?.to).toBe(sampleSai);
      expect(payParsed?.amount).toBe('10');

      const quotedContact = `»HUMOCO://contact?did=${encodeURIComponent(mixedCaseDid)}&name=Bob«`;
      expect(parseContactCard(quotedContact)).toEqual({
        did: sampleDid,
        name: 'Bob',
        syncUrls: undefined,
      });

      // Shortened prefix without checksum must remain rejected (fail-closed)
      expect(parseContactCard(`„kasse@${sampleDid}“`)).toBeNull();
    });

    it('H8/F6: rejects malformed humoco://contact URIs without falling back and rejects legacy card envelopes', () => {
      // Invalid prefix inside humoco://contact URI must fail closed (never fall through to embedded did:key)
      expect(parseContactCard(`humoco://contact?did=bad!prefix@${sampleDid}&name=Evil`)).toBeNull();
      expect(parseContactCard(`humoco://contact?name=NoDid`)).toBeNull();
      // Embedded chat text with punctuation prefix must never fall back to bare root did:key
      expect(parseContactCard(`Bitte an bad!prefix@${sampleDid} zahlen`)).toBeNull();

      // F6: Legacy card+sig or envelope without card_wire must be rejected
      expect(extractCardPayload(JSON.stringify({ card: { name: 'Legacy' }, sig: 'abc' }))).toBeNull();
      expect(extractCardPayload(JSON.stringify({ envelope: { did: sampleDid } }))).toBeNull();
      expect(extractCardPayload(JSON.stringify({ did: sampleDid }))).toBeNull();
      expect(parseHumocoInput(JSON.stringify({ card: { name: 'Legacy' }, sig: 'abc' }))).toBeNull();
    });

    it('normalizeSyncUrlInput normalizes schemes, loopback HTTP, default ports, subpaths, and rejects non-HTTP schemes', () => {
      expect(normalizeSyncUrlInput('')).toBe('');
      expect(normalizeSyncUrlInput('   \t ')).toBe('');
      expect(normalizeSyncUrlInput('sync.example.org')).toBe('https://sync.example.org/sync.php');
      expect(normalizeSyncUrlInput('http://remote.example/api/')).toBe('https://remote.example/api/sync.php');
      expect(normalizeSyncUrlInput('HTTP://LOCALHOST:8080/')).toBe('http://localhost:8080/sync.php');
      expect(normalizeSyncUrlInput('http://127.0.0.1:80')).toBe('http://127.0.0.1/sync.php');
      expect(normalizeSyncUrlInput('http://[::1]:8080/node')).toBe('http://[::1]:8080/node/sync.php');
      expect(normalizeSyncUrlInput('https://SYNC.Example.ORG:443/sync.php?token=1#frag')).toBe(
        'https://sync.example.org/sync.php'
      );
      expect(normalizeSyncUrlInput('Bitte hier synchronisieren: (https://node.example/sub/sync.php), danke!')).toBe(
        'https://node.example/sub/sync.php'
      );
      expect(normalizeSyncUrlInput('ftp://files.example.org/sync.php')).toBe('');
      expect(normalizeSyncUrlInput('javascript:alert(1)')).toBe('');
      expect(normalizeSyncUrlInput('data:text/html,hi')).toBe('');
      expect(normalizeSyncUrlInput('mailto:alice@example.org')).toBe('');
      expect(normalizeSyncUrlInput('https://user:pass@evil.example/sync.php')).toBe('');
      expect(normalizeSyncUrlInput('sync.example.org:8443')).toBe('https://sync.example.org:8443/sync.php');
      expect(normalizeSyncUrlInput('http://127.0.0.1:18081/d-0123456789abcdef')).toBe('http://127.0.0.1:18081/sync.php');
      expect(normalizeSyncUrlInput('https://sync.example.org/sub/d-A1B2C3D4E5F60718/')).toBe('https://sync.example.org/sub/sync.php');
      expect(normalizeSyncUrlInput('https://sync.example.org/d-xyz')).toBe('https://sync.example.org/d-xyz/sync.php');

      expect(
        parseContactCard(`humoco://contact?did=${encodeURIComponent(sampleDid)}&sync=javascript:alert(1)&sync=https://s1.example`)?.syncUrls
      ).toEqual(['https://s1.example/sync.php']);
    });

    it('covers payment text formatting variants, test flag parsing, contact sync capping, and additional deep-link schemes', () => {
      const uriOnly = buildPaymentRequestUri({ to: sampleDid, amount: '7', unit: 'Minuto', isTest: true });
      expect(uriOnly).toBe(`humoco://pay?to=${encodeURIComponent(sampleDid)}&amount=7&unit=Minuto&test=true&v=1`);

      const fakeT = ((_k: string, opts?: { defaultValue?: string }) => {
        const map: Record<string, string> = {
          'transfer.paymentRequestText.heading': 'Payment Request:',
          'transfer.paymentRequestText.recipient': 'To',
          'transfer.paymentRequestText.currency': 'Unit',
        };
        return map[_k] ?? opts?.defaultValue ?? _k;
      }) as TFunction;
      const unitOnlyText = buildPaymentRequestText(
        { to: sampleDid, name: 'Bob', unit: 'Taler' },
        fakeT,
      );
      expect(unitOnlyText).toContain('Payment Request:');
      expect(unitOnlyText).toContain(`To: Bob (${sampleDid})`);
      expect(unitOnlyText).toContain('Unit: Taler');

      const unitlessAmountUri = buildPaymentRequestUri({ to: sampleDid, amount: 42, note: 'Spende' });
      expect(unitlessAmountUri).toBe(
        `humoco://pay?to=${encodeURIComponent(sampleDid)}&note=Spende&v=1`
      );
      expect(unitlessAmountUri).not.toContain('amount=');

      const unitlessAmountText = buildPaymentRequestText({ to: sampleDid, amount: 42 });
      expect(unitlessAmountText).not.toContain('Betrag:');
      expect(unitlessAmountText).not.toContain('amount=42');

      expect(parsePaymentRequest(`humoco://pay?to=${encodeURIComponent(sampleDid)}&test=1`)?.isTest).toBe(true);
      expect(parsePaymentRequest(`humoco://pay?to=${encodeURIComponent(sampleDid)}&test=false`)?.isTest).toBe(false);

      const contactUri = buildContactUri({
        did: sampleDid,
        syncUrls: ['ftp://bad.example', 'javascript:alert(1)', 'https://s1.example/sync.php', 'https://s2.example', 'https://s3.example'],
      });
      expect(contactUri).toBe(
        `humoco://contact?did=${encodeURIComponent(sampleDid)}&sync=s1.example&sync=s2.example&sync=s3.example`
      );

      expect(extractHumocoDeepLink('Hier:\u200B\u00A0humoco://kit?data=abc123!')).toBe('humoco://kit?data=abc123');
      expect(extractHumocoDeepLink('humoco://recovery-req?id=r1.')).toBe('humoco://recovery-req?id=r1');
      expect(extractHumocoDeepLink('humoco://recovery-reply?share=s1;')).toBe('humoco://recovery-reply?share=s1');
    });

    it('supports humoco://sync URIs, short display URLs, and .json sync lists without /sync.php suffix', () => {
      expect(isSyncListJsonUrl('https://verein.de/sync-list.json')).toBe(true);
      expect(isSyncListJsonUrl('https://verein.de/sync-list.JSON?v=2')).toBe(true);
      expect(isSyncListJsonUrl('https://verein.de/sync.php')).toBe(false);

      expect(normalizeSyncUrlInput('https://verein.de/sync-list.json')).toBe('https://verein.de/sync-list.json');
      expect(normalizeSyncUrlInput('verein.de/community.json?cache=1')).toBe('https://verein.de/community.json');

      expect(formatShortSyncUrl('https://sync.example.org/sync.php')).toBe('https://sync.example.org');
      expect(formatShortSyncUrl('https://sync.example.org/team/sync.php')).toBe('https://sync.example.org/team');
      expect(formatShortSyncUrl('https://verein.de/sync-list.json')).toBe('https://verein.de/sync-list.json');

      const serverLink = buildSyncShareUri('https://sync.example.org/sync.php');
      expect(serverLink).toBe('humoco://sync?url=https%3A%2F%2Fsync.example.org');
      expect(parseSyncUri(serverLink)).toEqual({
        url: 'https://sync.example.org/sync.php',
        isList: false,
      });

      const listLink = buildSyncShareUri('https://verein.de/sync-list.json');
      expect(listLink).toBe('humoco://sync?url=https%3A%2F%2Fverein.de%2Fsync-list.json');
      expect(parseSyncUri(listLink)).toEqual({
        url: 'https://verein.de/sync-list.json',
        isList: true,
      });

      expect(extractHumocoDeepLink(`Schau mal: ${serverLink}!`)).toBe(serverLink);
      expect(normalizeSyncUrlInput(serverLink)).toBe('https://sync.example.org/sync.php');
      expect(normalizeSyncUrlInput(listLink)).toBe('https://verein.de/sync-list.json');
      expect(parseSyncUri('humoco://sync?url=javascript:alert(1)')).toBeNull();
      expect(parseSyncUri('humoco://sync?url=https://user:pass@evil.example/sync.php')).toBeNull();
    });
  });
});
