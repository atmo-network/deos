// Copyright (C) Parity Technologies (UK) Ltd.
// SPDX-License-Identifier: Apache-2.0

// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// 	http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
// Modified by DEOS. See ../DEOS-CORRECTION.md.
//! Benchmarking setup for cumulus-pallet-xcmp-queue

use crate::{weights_ext::get_average_page_pos, *};

use alloc::vec;
use codec::DecodeAll;
use frame_benchmarking::v2::*;
use frame_support::traits::Hooks;
use frame_system::RawOrigin;
use xcm::MAX_INSTRUCTIONS_TO_DECODE;

impl EnqueueXcmpMessagesResult {
	fn is_ok(&self) -> bool {
		!self.has_dropped_msgs && !self.has_out_of_weight_msgs
	}
}

// Keep the helper and signal decode identical to the regular benchmarks. Only the
// status geometry changes. Empty peers are suspended; a live target has a real page.
enum FullSignal {
	SuspendTail,
	RemoveTail,
	RemoveHead,
	RetainTail,
}

fn suspended_channels<T: Config>(
	count: u32,
) -> Result<BoundedVec<OutboundChannelDetails, T::MaxActiveOutboundChannels>, BenchmarkError> {
	(1..=count)
		.map(|id| OutboundChannelDetails::new(id.into()).with_suspended_state())
		.collect::<Vec<_>>()
		.try_into()
		.map_err(|_| BenchmarkError::Stop("outbound channel capacity changed"))
}

fn full_signal<T: Config>(
	case: FullSignal,
) -> Result<(ParaId, impl FnOnce()), BenchmarkError> {
	let capacity = T::MaxActiveOutboundChannels::get();
	let tail = capacity.checked_sub(1).ok_or(BenchmarkError::Stop("no outbound channels"))?;
	let index = if matches!(case, FullSignal::RemoveHead) { 0 } else { tail as usize };
	let mut channels = suspended_channels::<T>(capacity)?;
	let target = &mut channels[index];
	let para = target.recipient;
	let page = if matches!(case, FullSignal::SuspendTail | FullSignal::RetainTail) {
		let message = VersionedXcm::from(Xcm::<()>(vec![ClearOrigin]));
		let bytes = (XcmpMessageFormat::ConcatenatedVersionedXcm, message).encode();
		let page = WeakBoundedVec::<u8, T::MaxPageSize>::try_from(bytes)
			.map_err(|_| BenchmarkError::Stop("outbound page too small"))?;
		target.last_index = 1;
		target.queued_bytes = page.len() as u32;
		OutboundXcmpMessages::<T>::insert(para, 0, &page);
		Some(page)
	} else {
		None
	};
	if matches!(case, FullSignal::SuspendTail) {
		target.state = OutboundState::Ok;
	}
	assert_eq!(
		channels.encoded_size(),
		BoundedVec::<OutboundChannelDetails, T::MaxActiveOutboundChannels>::max_encoded_len()
	);
	OutboundXcmpStatus::<T>::put(&channels);
	let mut expected = channels.into_inner();
	match case {
		FullSignal::SuspendTail => expected[index].state = OutboundState::Suspended,
		FullSignal::RetainTail => expected[index].state = OutboundState::Ok,
		FullSignal::RemoveHead | FullSignal::RemoveTail => {
			expected.remove(index);
		},
	}
	Ok((para, move || {
		assert_eq!(OutboundXcmpStatus::<T>::get().into_inner(), expected);
		assert_eq!(OutboundXcmpMessages::<T>::try_get(para, 0).ok(), page);
	}))
}

enum BootstrapCase {
	DoubleFullTail,
	DoubleLastSlot,
	DoubleFullMiss,
	SimpleFullTail,
}

// Prepare one valid first page. Only the handler runs inside the marked block.
struct BootstrapRefusal {
	sender: ParaId,
	wire: Vec<u8>,
	expected: Vec<OutboundChannelDetails>,
}

impl BootstrapRefusal {
	fn prepare<T: Config>(case: BootstrapCase) -> Result<Self, BenchmarkError> {
		if T::WeightInfo::uncached_enqueue_xcmp_messages() == Weight::zero() {
			return Err(BenchmarkError::Stop("zero bootstrap would admit the page"));
		}
		let capacity = T::MaxActiveOutboundChannels::get();
		let tail = capacity.checked_sub(1).ok_or(BenchmarkError::Stop("no outbound channels"))?;
		let count = if matches!(case, BootstrapCase::DoubleLastSlot) { tail } else { capacity };
		let sender = if matches!(case, BootstrapCase::DoubleFullMiss) {
			capacity.checked_add(1).ok_or(BenchmarkError::Stop("no spare sender"))?
		} else {
			capacity
		}
		.into();
		let channels = suspended_channels::<T>(count)?;
		OutboundXcmpStatus::<T>::put(&channels);
		let mut expected = channels.into_inner();
		match case {
			BootstrapCase::DoubleFullTail => {
				expected[tail as usize].flags =
					OutboundChannelFlags::CONCATENATED_OPAQUE_VERSIONED_XCM_SUPPORT;
			},
			BootstrapCase::DoubleLastSlot => {
				let mut added = OutboundChannelDetails::new(sender);
				added.flags = OutboundChannelFlags::CONCATENATED_OPAQUE_VERSIONED_XCM_SUPPORT;
				expected.push(added);
			},
			BootstrapCase::DoubleFullMiss | BootstrapCase::SimpleFullTail => {},
		}
		if T::XcmpQueue::footprint(sender) != QueueFootprint::default() {
			return Err(BenchmarkError::Stop("sender queue must be empty"));
		}
		let message = VersionedXcm::from(Xcm::<()>(vec![ClearOrigin]));
		let payload = message.encode();
		let simple = matches!(case, BootstrapCase::SimpleFullTail);
		let wire = if simple {
			(XcmpMessageFormat::ConcatenatedVersionedXcm, message).encode()
		} else {
			(XcmpMessageFormat::ConcatenatedOpaqueVersionedXcm, &payload).encode()
		};
		// Refusal precedes body decoding. Check the actual wire with an independent meter.
		let mut body = &wire[..];
		let encoding = match XcmpMessageFormat::decode(&mut body) {
			Ok(XcmpMessageFormat::ConcatenatedVersionedXcm) if simple => XcmEncoding::Simple,
			Ok(XcmpMessageFormat::ConcatenatedOpaqueVersionedXcm) if !simple => XcmEncoding::Double,
			_ => return Err(BenchmarkError::Stop("invalid bootstrap format")),
		};
		let batch = Pallet::<T>::take_first_concatenated_xcms(
			&mut body,
			encoding,
			XCM_BATCH_SIZE,
			&mut WeightMeter::new(),
		)
		.map_err(|_| BenchmarkError::Stop("invalid bootstrap payload"))?;
		assert!(body.is_empty() && batch.len() == 1 && &batch[0][..] == payload.as_slice());
		Ok(Self { sender, wire, expected })
	}

	fn run<T: Config>(&self) -> (usize, Weight) {
		let page = (self.sender, 1, self.wire.as_slice());
		Pallet::<T>::handle_xcmp_messages(core::iter::once(page), Weight::zero())
	}

	fn verify<T: Config>(&self, result: (usize, Weight)) {
		assert_eq!(result, (0, Weight::zero()));
		assert_eq!(OutboundXcmpStatus::<T>::get().into_inner(), self.expected);
		assert_eq!(T::XcmpQueue::footprint(self.sender), QueueFootprint::default());
	}
}

#[benchmarks]
mod benchmarks {
	use super::*;

	/// Modify any of the `QueueConfig` fields with a new `u32` value.
	///
	/// Used as weight for:
	/// - update_suspend_threshold
	/// - update_drop_threshold
	/// - update_resume_threshold
	#[benchmark]
	fn set_config_with_u32() {
		#[extrinsic_call]
		Pallet::<T>::update_resume_threshold(RawOrigin::Root, 1);
	}

	/// Add a XCMP message of `n` bytes to the message queue.
	///
	/// The message will be added on a new page and also, the `BookState` will be added
	/// to the ready ring.
	#[benchmark]
	fn enqueue_n_bytes_xcmp_message(n: Linear<0, { MaxXcmpMessageLenOf::<T>::get() }>) {
		#[cfg(test)]
		{
			mock::EnqueuedMessages::set(vec![]);
		}

		let msg = BoundedVec::try_from(vec![0; n as usize]).unwrap();

		#[cfg(not(test))]
		let fp_before = T::XcmpQueue::footprint(0.into());
		#[block]
		{
			assert!(Pallet::<T>::enqueue_xcmp_messages(
				0.into(),
				&[msg.as_bounded_slice()],
				true,
				&mut WeightMeter::new()
			)
			.is_ok());
		}
		#[cfg(not(test))]
		{
			let fp_after = T::XcmpQueue::footprint(0.into());
			assert_eq!(fp_after.ready_pages, fp_before.ready_pages + 1);
		}
	}

	/// Add `n` XCMP message of 0 bytes to the message queue.
	///
	/// Only for the first message a new page will be created and the `BookState` will be added
	/// to the ready ring.
	#[benchmark]
	fn enqueue_n_empty_xcmp_messages(n: Linear<0, 1000>) {
		#[cfg(test)]
		{
			mock::EnqueuedMessages::set(vec![]);
			<QueueConfig<T>>::set(QueueConfigData {
				suspend_threshold: 1100,
				drop_threshold: 1100,
				resume_threshold: 1100,
			});
		}

		let msg = BoundedVec::new();
		let msgs = vec![msg.as_bounded_slice(); n as usize];

		#[cfg(not(test))]
		let fp_before = T::XcmpQueue::footprint(0.into());
		#[block]
		{
			assert!(Pallet::<T>::enqueue_xcmp_messages(
				0.into(),
				&msgs,
				true,
				&mut WeightMeter::new()
			)
			.is_ok());
		}
		#[cfg(not(test))]
		{
			let fp_after = T::XcmpQueue::footprint(0.into());
			if !msgs.is_empty() {
				assert_eq!(fp_after.ready_pages, fp_before.ready_pages + 1);
			}
		}
	}

	/// Add an XCMP message of 0 bytes to the message queue at the provided position
	/// on an existing page.
	#[benchmark(pov_mode = Measured)]
	fn enqueue_empty_xcmp_message_at(
		n: Linear<0, { crate::MaxXcmpMessageLenOf::<T>::get() - 10 }>,
	) {
		#[cfg(test)]
		{
			mock::EnqueuedMessages::set(vec![]);
		}

		assert!(Pallet::<T>::enqueue_xcmp_messages(
			0.into(),
			&[BoundedVec::try_from(vec![0; n as usize]).unwrap().as_bounded_slice()],
			true,
			&mut WeightMeter::new()
		)
		.is_ok());

		#[cfg(not(test))]
		let fp_before = T::XcmpQueue::footprint(0.into());
		#[block]
		{
			assert!(Pallet::<T>::enqueue_xcmp_messages(
				0.into(),
				&[BoundedVec::new().as_bounded_slice()],
				true,
				&mut WeightMeter::new()
			)
			.is_ok());
		}
		#[cfg(not(test))]
		{
			let fp_after = T::XcmpQueue::footprint(0.into());
			assert_eq!(fp_after.ready_pages, fp_before.ready_pages);
		}
	}

	/// Add `n` pages to the message queue.
	///
	/// We add one page by enqueueing a maximal size message which fills it.
	#[benchmark]
	fn enqueue_n_full_pages(n: Linear<0, 100>) {
		#[cfg(test)]
		{
			mock::EnqueuedMessages::set(vec![]);
		}
		<QueueConfig<T>>::set(QueueConfigData {
			suspend_threshold: 200,
			drop_threshold: 200,
			resume_threshold: 200,
		});

		let max_msg_len = MaxXcmpMessageLenOf::<T>::get() as usize;
		let mut msgs = vec![];
		for _i in 0..n {
			let msg = BoundedVec::try_from(vec![0; max_msg_len]).unwrap();
			msgs.push(msg);
		}

		#[cfg(not(test))]
		let fp_before = T::XcmpQueue::footprint(0.into());
		#[block]
		{
			assert!(Pallet::<T>::enqueue_xcmp_messages(
				0.into(),
				&msgs.iter().map(|msg| msg.as_bounded_slice()).collect::<Vec<_>>(),
				true,
				&mut WeightMeter::new()
			)
			.is_ok());
		}
		#[cfg(not(test))]
		{
			let fp_after = T::XcmpQueue::footprint(0.into());
			assert_eq!(fp_after.ready_pages, fp_before.ready_pages + n);
		}
	}

	#[benchmark(pov_mode = Measured)]
	fn enqueue_1000_small_xcmp_messages() {
		#[cfg(test)]
		{
			<QueueConfig<T>>::set(QueueConfigData {
				suspend_threshold: 1100,
				drop_threshold: 1100,
				resume_threshold: 1100,
			});
		}

		assert!(Pallet::<T>::enqueue_xcmp_messages(
			0.into(),
			&[BoundedVec::try_from(vec![
				0;
				get_average_page_pos(MaxXcmpMessageLenOf::<T>::get())
					as usize
			])
			.unwrap()
			.as_bounded_slice()],
			true,
			&mut WeightMeter::new()
		)
		.is_ok());

		let mut msgs = vec![];
		for _i in 0..1000 {
			msgs.push(BoundedVec::try_from(vec![0; 3]).unwrap());
		}

		#[cfg(not(test))]
		let fp_before = T::XcmpQueue::footprint(0.into());
		#[block]
		{
			assert!(Pallet::<T>::enqueue_xcmp_messages(
				0.into(),
				&msgs.iter().map(|msg| msg.as_bounded_slice()).collect::<Vec<_>>(),
				true,
				&mut WeightMeter::new()
			)
			.is_ok());
		}
		#[cfg(not(test))]
		{
			let fp_after = T::XcmpQueue::footprint(0.into());
			assert_eq!(fp_after.ready_pages, fp_before.ready_pages);
		}
	}

	#[benchmark]
	fn suspend_channel() {
		let para = 123.into();
		let data = ChannelSignal::Suspend.encode();

		#[block]
		{
			ChannelSignal::decode_all(&mut &data[..]).unwrap();
			Pallet::<T>::suspend_channel(para);
		}

		assert_eq!(
			OutboundXcmpStatus::<T>::get()
				.iter()
				.find(|p| p.recipient == para)
				.unwrap()
				.state,
			OutboundState::Suspended
		);
	}

	#[benchmark]
	fn resume_channel() {
		let para = 123.into();
		let data = ChannelSignal::Resume.encode();

		Pallet::<T>::suspend_channel(para);

		#[block]
		{
			ChannelSignal::decode_all(&mut &data[..]).unwrap();
			Pallet::<T>::resume_channel(para);
		}

		assert!(
			OutboundXcmpStatus::<T>::get().iter().all(|p| p.recipient != para),
			"No messages in the channel; therefore removed."
		);
	}

	#[benchmark(extra)]
	fn suspend_channel_full_tail() -> Result<(), BenchmarkError> {
		let (para, check) = full_signal::<T>(FullSignal::SuspendTail)?;
		let data = ChannelSignal::Suspend.encode();

		#[block]
		{
			ChannelSignal::decode_all(&mut &data[..]).unwrap();
			Pallet::<T>::suspend_channel(para);
		}

		check();
		Ok(())
	}

	#[benchmark(extra)]
	fn resume_channel_full_remove_tail() -> Result<(), BenchmarkError> {
		let (para, check) = full_signal::<T>(FullSignal::RemoveTail)?;
		let data = ChannelSignal::Resume.encode();

		#[block]
		{
			ChannelSignal::decode_all(&mut &data[..]).unwrap();
			Pallet::<T>::resume_channel(para);
		}

		check();
		Ok(())
	}

	#[benchmark(extra)]
	fn resume_channel_full_remove_head() -> Result<(), BenchmarkError> {
		let (para, check) = full_signal::<T>(FullSignal::RemoveHead)?;
		let data = ChannelSignal::Resume.encode();

		#[block]
		{
			ChannelSignal::decode_all(&mut &data[..]).unwrap();
			Pallet::<T>::resume_channel(para);
		}

		check();
		Ok(())
	}

	#[benchmark(extra)]
	fn resume_channel_full_retain_tail() -> Result<(), BenchmarkError> {
		let (para, check) = full_signal::<T>(FullSignal::RetainTail)?;
		let data = ChannelSignal::Resume.encode();

		#[block]
		{
			ChannelSignal::decode_all(&mut &data[..]).unwrap();
			Pallet::<T>::resume_channel(para);
		}

		check();
		Ok(())
	}

	#[benchmark(extra)]
	fn refuse_double_full_tail() -> Result<(), BenchmarkError> {
		let fixture = BootstrapRefusal::prepare::<T>(BootstrapCase::DoubleFullTail)?;
		let result;
		#[block]
		{
			result = fixture.run::<T>();
		}
		fixture.verify::<T>(result);
		Ok(())
	}

	#[benchmark(extra)]
	fn refuse_double_last_slot() -> Result<(), BenchmarkError> {
		let fixture = BootstrapRefusal::prepare::<T>(BootstrapCase::DoubleLastSlot)?;
		let result;
		#[block]
		{
			result = fixture.run::<T>();
		}
		fixture.verify::<T>(result);
		Ok(())
	}

	#[benchmark(extra)]
	fn refuse_double_full_miss() -> Result<(), BenchmarkError> {
		let fixture = BootstrapRefusal::prepare::<T>(BootstrapCase::DoubleFullMiss)?;
		let result;
		#[block]
		{
			result = fixture.run::<T>();
		}
		fixture.verify::<T>(result);
		Ok(())
	}

	#[benchmark(extra)]
	fn refuse_simple_full_tail() -> Result<(), BenchmarkError> {
		let fixture = BootstrapRefusal::prepare::<T>(BootstrapCase::SimpleFullTail)?;
		let result;
		#[block]
		{
			result = fixture.run::<T>();
		}
		fixture.verify::<T>(result);
		Ok(())
	}

	/// Split a singular XCM.
	#[benchmark]
	fn take_first_concatenated_xcm(
		n: Linear<0, { MAX_INSTRUCTIONS_TO_DECODE as u32 - MAX_XCM_DECODE_DEPTH }>,
	) {
		let mut xcm = Xcm::<T>(vec![ClearOrigin; n as usize]);
		for _ in 0..MAX_XCM_DECODE_DEPTH - 1 {
			xcm = Xcm::<T>(vec![Instruction::SetAppendix(xcm)]);
		}
		let data = VersionedXcm::<T>::from(xcm).encode();

		#[block]
		{
			Pallet::<T>::take_first_concatenated_xcm(&mut &data[..], &mut WeightMeter::new())
				.unwrap();
		}
	}

	/// Benchmark the migration for a maximal sized message.
	#[benchmark]
	fn on_idle_good_msg() {
		use migration::v3;

		let block = 5;
		let para = ParaId::from(4);
		let message = vec![123u8; MaxXcmpMessageLenOf::<T>::get() as usize];
		let message_metadata = vec![(block, XcmpMessageFormat::ConcatenatedVersionedXcm)];

		v3::InboundXcmpMessages::<T>::insert(para, block, message);
		v3::InboundXcmpStatus::<T>::set(Some(vec![v3::InboundChannelDetails {
			sender: para,
			state: v3::InboundState::Ok,
			message_metadata,
		}]));

		#[block]
		{
			Pallet::<T>::on_idle(0u32.into(), Weight::MAX);
		}
	}

	/// Benchmark the migration with a 64 KiB message that will not be possible to enqueue.
	#[benchmark]
	fn on_idle_large_msg() {
		use migration::v3;

		let block = 5;
		let para = ParaId::from(4);
		let message = vec![123u8; 1 << 16]; // 64 KiB message
		let message_metadata = vec![(block, XcmpMessageFormat::ConcatenatedVersionedXcm)];

		v3::InboundXcmpMessages::<T>::insert(para, block, message);
		v3::InboundXcmpStatus::<T>::set(Some(vec![v3::InboundChannelDetails {
			sender: para,
			state: v3::InboundState::Ok,
			message_metadata,
		}]));

		#[block]
		{
			Pallet::<T>::on_idle(0u32.into(), Weight::MAX);
		}
	}

	impl_benchmark_test_suite!(Pallet, crate::mock::new_test_ext(), crate::mock::Test);
}
