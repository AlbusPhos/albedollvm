// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

#pragma once
#include "rust/cxx.h"
#include <cstdint>
#include <memory>

struct SharedPacket;

class CxxCipherEngine {
public:
    explicit CxxCipherEngine(uint64_t seed);
    uint64_t process(rust::Slice<const uint8_t> data) const;
    uint64_t round_count() const;

private:
    uint64_t seed_;
    mutable uint64_t rounds_;
};

std::unique_ptr<CxxCipherEngine> new_cipher_engine(uint64_t seed);
SharedPacket cxx_transform_packet(SharedPacket pkt, uint64_t salt);
uint64_t cxx_invoke_rust_callback(rust::Slice<const uint64_t> items);
uint64_t cxx_may_throw(bool should_throw, uint64_t val);
