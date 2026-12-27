#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "btd_int.h"

#define L2CAP_PSM_AVDTP 0x0019u

/* Global HCI ACL max data length (read from HCI_Read_Buffer_Size) and UART baud. */
extern uint16_t _acl_pkt_len;
extern uint32_t _bt_uart_baud;

/* Extended L2CAP helpers added in patched btd_l2cap.c */
l2cap_chan_t* l2cap_chan_open_new(uint16_t handle, uint16_t psm);
uint16_t      l2cap_chan_remote_mtu(const l2cap_chan_t* ch);

/* Return true if Bluetooth Class of Device indicates an Audio/Video speaker/headset. */
bool bt_cod_is_audio_sink(uint32_t cod);
/* Return true if device is an A2DP audio sink (by CoD, or name fallback on bonded reconnect). */
bool bt_dev_is_audio_sink(const bt_device_t* dev);

/* Lifecycle hooks called from btd_classic.c / btd_l2cap.c / btd.c */
void bt_a2dp_init(void);
void bt_a2dp_start(uint16_t handle, const uint8_t* addr, bool defer_for_peer);
void bt_a2dp_stop(bool close_channels);
void bt_a2dp_link_closed(uint16_t handle);

/* L2CAP AVDTP hooks */
bool bt_a2dp_can_accept_channel(uint16_t handle);
void bt_a2dp_accept_channel(l2cap_chan_t* ch);
void bt_a2dp_channel_closed(l2cap_chan_t* ch);
void bt_a2dp_on_data(l2cap_chan_t* ch, const uint8_t* payload, size_t len);

/* Periodic step called from bt_loop() — drives AVDTP handshake & RTP/SBC pacing. */
void bt_a2dp_step(void);

/* True when A2DP is open and actively streaming (keeps bt_loop tightly polled). */
bool bt_a2dp_is_streaming(void);
bool bt_a2dp_is_active(void);
bool bt_a2dp_owns_handle(uint16_t handle);

/* Non-blocking PCM ingestion from audiod (/dev/bt0 write): 48kHz stereo S16LE.
 * Returns bytes accepted (0 when ring buffer is above target high-water mark,
 * -1 when no A2DP sink is active). */
int  bt_a2dp_write_pcm(const void* buf, int size);

/* Human/machine-readable status string for `dev_cmd("/dev/bt0", "a2dp_state")`. */
void bt_a2dp_format_state(char* out, size_t out_sz);
