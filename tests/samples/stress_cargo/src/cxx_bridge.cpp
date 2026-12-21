// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

#include "stress_cargo/src/ffi_abi.rs.h"
#include <stdexcept>

CxxCipherEngine::CxxCipherEngine(uint64_t seed) : seed_(seed), rounds_(0) {}

uint64_t CxxCipherEngine::process(rust::Slice<const uint8_t> data) const {
    uint64_t acc = seed_;
    for (uint8_t b : data) {
        acc = (acc ^ static_cast<uint64_t>(b)) * 0x100000001b3ULL;
        acc = (acc << 13) | (acc >> 51);
    }
    rounds_ += 1;
    return acc;
}

uint64_t CxxCipherEngine::round_count() const {
    return rounds_;
}

std::unique_ptr<CxxCipherEngine> new_cipher_engine(uint64_t seed) {
    return std::make_unique<CxxCipherEngine>(seed);
}

SharedPacket cxx_transform_packet(SharedPacket pkt, uint64_t salt) {
    pkt.tag ^= salt;
    pkt.payload_a = (pkt.payload_a + salt) ^ (pkt.tag >> 7);
    pkt.payload_b = (pkt.payload_b * 0x9E3779B97F4A7C15ULL) + pkt.payload_a;
    return pkt;
}

uint64_t cxx_invoke_rust_callback(rust::Slice<const uint64_t> items) {
    uint64_t total = 0;
    for (size_t i = 0; i < items.size(); ++i) {
        total ^= rust_mix_step(items[i], static_cast<uint64_t>(i));
    }
    return total;
}

uint64_t cxx_may_throw(bool should_throw, uint64_t val) {
    if (should_throw) {
        throw std::runtime_error("intentional_cxx_exception_probe");
    }
    return val ^ 0xA5A5A5A5A5A5A5A5ULL;
}
