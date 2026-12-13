# Intent: i want this aidlc owns looping command to loop an intent for working to the end of test stage, review and apporve by agents eachb of stage

## Problem
The requester wants an intent to progress through the end of Test with agent review and approval at each stage. Proposed by requester: an AI-DLC-owned looping command. The request does not describe a measured pain point or quantify the effort involved.

The current workflow documents one command and a human gate per stage: “You approve each gate” and “Humans decide” ([README](../../../README.md#the-loop)). The requested agent approvals therefore raise an unresolved question about human gate authority.

## Who
The requester asked for the change. People using AI-DLC to work on an intent are affected. Who decides whether agents may approve gates, and under what conditions, is not specified.

## Outcome
An intent can be worked through the end of Test with review and approval at each applicable stage, in a manner consistent with the authority and exceptions agreed for those gates.

## Signals of success
- An agreed representative intent can be followed from Plan through the end of Test; its stage outcomes and final stopping point are observable.
- For each applicable stage, a reviewer can inspect evidence of the requested agent review and the approval decision, including who or what made it.
- A check can confirm that gate decisions follow the agreed authority and that unresolved or unsuccessful reviews do not silently appear approved.

## Out of scope
- Deploy and Maintain are beyond the requested endpoint; their automation is not requested.
- Open questions: Does agent approval replace, recommend to, or require confirmation from a human? Which stages require agent review and approval, including Test itself? What happens on rejection, failure, ambiguity, or a required human decision? What evidence and authority are required? Can the loop start from an existing stage, and what are its stopping limits?
- No gate is approved or decided by this intent artifact.
