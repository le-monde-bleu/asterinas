// SPDX-License-Identifier: MPL-2.0
pub(super) type Router = ext_flow_dense::Plugin;
pub(super) type Bundle = ext_flow_basic::Plugin;
pub(super) type Runner = ext_flow_event::Plugin;
pub(super) type HeapBackend = ext_mem_pages::Plugin;
pub(super) type Records = ext_rt_fixed::Plugin;
pub(super) type Control = ext_rt_ordered::Plugin;
pub(super) type Scheduling = ext_rt_fifo::Plugin<RunQueue>;
pub(super) type RunQueue = ext_rt_ring::Plugin;
