/* SPDX-License-Identifier: MPL-2.0 */
/* x86-64 prototype reservation, including section padding. */
iot_image = ABSOLUTE(__kernel_end - __kernel_start);
iot_stacks = 8 * 128 * 4096;
iot_heap = 1048576;
iot_limit = 8388608;
ASSERT(iot_image + iot_stacks + iot_heap <= iot_limit, "IoT budget exceeded")
